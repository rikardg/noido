//! What a document window asks of the shell around it, and the shell: on
//! macOS, the one process that holds every document window, each a
//! deferred viewport of a hidden root.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError, Weak, mpsc};
use std::time::{Duration, Instant};

use eframe::egui::{self, ViewportBuilder, ViewportCommand, ViewportId};
use noido_core::Target;
use noido_state::Frame;

use crate::app::{Incoming, NoidoApp, RETRY_WAIT};
use crate::feed::Feeds;
use crate::instance::{Activation, Answer, AppRequests, Reply};
use crate::leave::{Leaving, Question, Unsaved};
use crate::pane::Pane;
use crate::windows::{Windows, folded};

/// What a document window asks the shell to do.
#[derive(Debug)]
pub enum Request {
    /// Open `path` in a window, going to `target`.
    Open {
        path: PathBuf,
        target: Option<Target>,
        /// Where to say how it went, for a file asked for from outside.
        reply: Option<Reply>,
    },
    /// Say that `link`, asked for from outside, can't be opened, and why:
    /// it names no file that could have a window.
    Unreadable { link: OsString, reason: String },
    /// Show the file picker.
    OpenPanel,
    /// Close every window and quit, but ask first if there is something
    /// that can't be saved.
    Quit,
    /// Quit, though the reader was told what isn't saved.
    QuitAnyway,
    /// Quit without asking: nobody may be there to answer.
    QuitNow,
    /// The window was asked to close (its close button, Mod+W).
    Closed(ViewportId),
    /// Close the window, though the reader was told that it isn't saved.
    CloseAnyway(ViewportId),
    /// The menu's "Clear recent" was chosen.
    ClearRecent,
    /// The document of the load `load` turned out to be the file `real`,
    /// not the one its window was opened under.
    Resolved { load: u64, real: PathBuf },
    /// A document's load, done on a worker, has finished.
    Loaded(Box<Loaded>),
    /// The recent files that the look `look` found gone from disk.
    RecentGone { look: u64, gone: Vec<PathBuf> },
}

/// A finished load: the document's app, or why it couldn't be built.
pub struct Loaded {
    /// Which [`Loading`] it finishes: one given up may still end, after the
    /// file was opened again.
    id: u64,
    app: Result<NoidoApp, String>,
}

impl std::fmt::Debug for Loaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loaded")
            .field("id", &self.id)
            .field("app", &self.app.as_ref().map(|_| "NoidoApp"))
            .finish()
    }
}

/// What the native menu (or a click on the Dock icon) asks of the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum MenuCommand {
    /// The focused window's settings.
    Settings,
    /// The focused window's Typesetting page.
    EditPresets,
    /// The focused window's document info.
    DocumentInfo,
    /// The Open panel.
    Open,
    /// The app was opened again with no window showing.
    Reopen,
    /// The recent files' "Clear Menu".
    ClearRecent,
    /// macOS asked noido to quit, and [`Shell::saver`] said not to yet.
    Quit,
}

/// Where the shell takes the menu's commands from.
pub type TakeMenu = Box<dyn FnMut() -> Vec<MenuCommand>>;

/// Told, in each frame of the window in focus, whether it shows its
/// document: the menu's items for one are disabled without.
pub type SayDocument = Arc<dyn Fn(bool) + Send + Sync>;

/// Shows the app if it is hidden.
pub type Unhide = Box<dyn Fn()>;

/// A way to send [`Request`]s to the shell and wake it: the shell's
/// hidden root only runs when woken.
#[derive(Clone)]
pub struct Requests {
    tx: mpsc::Sender<Request>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// Launches handing their file over, told when a quit is asked for.
    app_requests: Option<AppRequests>,
}

impl Requests {
    pub fn new(tx: mpsc::Sender<Request>, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            tx,
            wake,
            app_requests: None,
        }
    }

    /// Sends `request` and wakes the shell. A shell that has gone is
    /// not an error: the window is going too. A quit turns launches away
    /// from here on, not once the shell gets to it: until then it would
    /// send them to a window about to go.
    pub fn send(&self, request: Request) {
        if let (Request::Quit | Request::QuitAnyway | Request::QuitNow, Some(launches)) =
            (&request, &self.app_requests)
        {
            launches.quit();
        }
        let _ = self.tx.send(request);
        (self.wake)();
    }
}

/// Builds a document's app for the window `viewport`; the message says
/// why it couldn't. Production: [`crate::document::open`]; tests: fakes.
/// It reads the file and keys it, so it runs on a worker thread. The file
/// comes by the path it was asked for, which it is shown by, and by its
/// real path, so that nobody looks that up again: on a busy share it can
/// take seconds each time.
pub type OpenDoc =
    Arc<dyn Fn(&Path, &Path, Option<Target>, ViewportId) -> Result<NoidoApp, String> + Send + Sync>;

/// A load to run off the main thread.
pub type Job = Box<dyn FnOnce() + Send>;

/// Runs a [`Job`]: on a thread of its own, or in tests when they say.
pub type Spawn = Box<dyn FnMut(Job)>;

/// Runs each load on a thread of its own.
pub fn on_a_thread() -> Spawn {
    Box::new(|job| {
        std::thread::Builder::new()
            .name("noido-load".into())
            .spawn(job)
            .expect("cannot start a thread to load a document");
    })
}

/// Where to say that a file is opening, and how it went: once it was tried,
/// or the app quits.
pub type Answerer = Box<dyn FnMut(Answer)>;

/// Finds a file's real path; tests: one that takes its time.
type LookUp = Arc<dyn Fn(&Path) -> PathBuf + Send + Sync>;

/// How long an open waits for the file's real path, or files that come
/// together for all of theirs, before their windows come up without. A share
/// that is busy or asleep takes seconds to answer.
const LOOK_UP_WAIT: Duration = Duration::from_millis(if cfg!(test) { 30_000 } else { 100 });

/// How long closing one window waits for its save, to say so if it fails.
/// Past that it closes, and the save goes on: the other windows must not
/// hang along with a disk.
const CLOSE_WAIT: Duration = Duration::from_secs(if cfg!(test) { 30 } else { 1 });

/// How long quitting with something unsaved waits for the list of open
/// documents, which is written after it.
const LIST_WAIT: Duration = Duration::from_secs(if cfg!(test) { 30 } else { 2 });

/// Where a file is, as far as is known when its window comes up.
struct Found {
    /// Its real path, or the one it was asked for by.
    path: PathBuf,
    /// Where its real path will come in, if it isn't known yet.
    later: Option<mpsc::Receiver<PathBuf>>,
}

/// Where `path` is, waiting until `end` for its `real` path. An answer that
/// is there by then is taken, however late this is called.
fn found_by(path: &Path, real: mpsc::Receiver<PathBuf>, end: Instant) -> Found {
    match real.recv_timeout(end.saturating_duration_since(Instant::now())) {
        Ok(path) => Found { path, later: None },
        Err(_) => Found {
            path: std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()),
            later: Some(real),
        },
    }
}

/// A document being loaded, and who asked for it.
struct Loading {
    id: u64,
    /// Its window, or the one it will get.
    window: ViewportId,
    target: Option<Target>,
    /// Where to answer every open asked while it loads, the one that
    /// started it first.
    waiting: Vec<Option<Answerer>>,
    /// For a document restored at the start, which has no window until it
    /// has loaded: whether the Open panel was wanted before, to go back to
    /// if no restored document opens. None once the reader asks for it.
    panel_before: Option<bool>,
}

fn answerer(mut reply: Reply) -> Answerer {
    Box::new(move |answer| reply.send(answer))
}

/// Why a document whose window was closed while it was opening isn't open.
pub const GIVEN_UP: &str = "closed before it was open";

/// How many of its first frames the shell hides the root in: eframe shows
/// the root after its first frame, and hiding it every frame would keep
/// waking it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const HIDE_FRAMES: u32 = 3;

/// The recent files as the native menu offers them: the whole names, for
/// a menu AppKit sizes itself, and the paths.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn recent_entries(paths: &[PathBuf]) -> Vec<(String, PathBuf)> {
    noido_core::recent(paths)
        .into_iter()
        .map(|entry| (entry.label, entry.path))
        .collect()
}

/// How long after launching the shell still waits for documents before
/// it shows the Open panel by itself: Finder's opens can come just after
/// launching has finished.
const START_QUIET: Duration = Duration::from_millis(300);

/// Whether an app opened by itself, with no document, shows the Open
/// panel: once launching has settled, if nothing was asked to open by
/// then (Finder's opens, a launch handing over, documents restored).
#[derive(Clone, Debug, Default)]
struct StartPanel {
    /// Still to decide: the app was opened with no document, and nothing
    /// has been asked to open since.
    wanted: bool,
    /// When launching has settled.
    settled_at: Option<Instant>,
}

impl StartPanel {
    /// For an app opened with no document.
    fn wanted() -> Self {
        Self {
            wanted: true,
            settled_at: None,
        }
    }

    /// Launching finished at `now`; only the first call counts. Whether
    /// the shell has to be woken when launching has settled.
    fn launched(&mut self, now: Instant) -> bool {
        if self.settled_at.is_some() {
            return false;
        }
        self.settled_at = Some(now + START_QUIET);
        self.wanted
    }

    /// Wanted again (`wanted`), as before the documents restored at the
    /// start, none of which opened. How long until the shell has to be
    /// woken to show it, if launching hasn't settled yet at `now`.
    fn restore(&mut self, wanted: bool, now: Instant) -> Option<Duration> {
        self.wanted = wanted;
        let at = self.settled_at.filter(|_| wanted)?;
        (at > now).then(|| at - now)
    }

    /// Something was asked to open: no panel.
    fn opened(&mut self) {
        self.wanted = false;
    }

    /// Whether to show the panel now; true once at most.
    fn due(&mut self, now: Instant) -> bool {
        let due = self.wanted && self.settled_at.is_some_and(|at| now >= at);
        if due {
            self.wanted = false;
        }
        due
    }
}

/// One document window, up from when its document begins to load.
struct Window {
    /// Locked by the window's own callback, which must be `Send + Sync`;
    /// every callback runs on the main thread, so it is never contended.
    pane: Arc<Mutex<Pane>>,
    title: String,
    activation: Activation,
    /// The frame the window opens with.
    opens_at: Option<Frame>,
    /// Whether the window takes the focus when it opens: a restored one
    /// doesn't while a document asked for is open or loading.
    active: bool,
    /// The window to give the focus back to once this one is up, which
    /// AppKit puts in front even when it opens without the focus.
    hand_focus: Arc<Mutex<Option<ViewportId>>>,
}

/// How a new window opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opens {
    /// In front, with the focus.
    InFront,
    /// Without the focus, behind a document asked for: the window given.
    Behind(ViewportId),
}

impl Window {
    /// A window titled after the file `name`, opening at `frame`.
    fn new(
        name: &str,
        pane: Pane,
        activation: Activation,
        frame: Option<Frame>,
        opens: Opens,
    ) -> Window {
        Window {
            pane: Arc::new(Mutex::new(pane)),
            title: format!("{name} — noido"),
            activation,
            opens_at: frame,
            active: opens == Opens::InFront,
            hand_focus: Arc::new(Mutex::new(match opens {
                Opens::Behind(window) => Some(window),
                Opens::InFront => None,
            })),
        }
    }
}

/// The panes of the windows there are, or were.
type Panes = Vec<(ViewportId, Weak<Mutex<Pane>>)>;

/// What is saved before quitting: the documents that are in, each with its
/// window, and the settings and presets.
struct Saving<'a> {
    apps: Vec<(ViewportId, &'a mut NoidoApp)>,
    feeds: &'a Feeds,
    retry_wait: Duration,
    /// [`Shell::left_unsaved`].
    left_unsaved: &'a AtomicBool,
}

impl Saving<'_> {
    /// Saves all of it, and gives what can't be, as
    /// [`save_again`](Self::save_again) does.
    fn save_all(&mut self) -> Vec<(ViewportId, Unsaved)> {
        // As `save_or_why` does for one, but a step at a time for all: the
        // writes, and the wait for the second try, go on side by side.
        for (_, app) in &mut self.apps {
            app.save_now();
        }
        // The windows share one store and one writer; a test's may not.
        for (_, app) in &self.apps {
            app.flush_saves();
        }
        self.save_again()
    }

    /// Tries once more to save every document, waiting no longer than for
    /// one, and gives the windows of those that can't be. Settings and
    /// presets, whose first try is in that time too, come with the root,
    /// which is no window.
    fn save_again(&mut self) -> Vec<(ViewportId, Unsaved)> {
        for (_, app) in &mut self.apps {
            app.save_now();
        }
        let end = Instant::now() + self.retry_wait;
        let documents = self.apps.iter().filter_map(|(id, app)| {
            let left = end.saturating_duration_since(Instant::now());
            Some((*id, app.unsaved_after(left)?))
        });
        let mut unsaved: Vec<_> = documents.collect();
        let choices = self.feeds.save_by(end).into_iter();
        unsaved.extend(choices.map(|unsaved| (ViewportId::ROOT, unsaved)));
        unsaved
    }

    /// Says on stderr what is lost by quitting now, if anything.
    fn leave(&self, unsaved: Vec<(ViewportId, Unsaved)>) {
        for (_, unsaved) in unsaved {
            eprintln!("noido: {unsaved}");
            self.left_unsaved.store(true, Ordering::SeqCst);
        }
        if self.left_unsaved.load(Ordering::SeqCst) {
            // Some may hang rather than fail.
            for (_, app) in &self.apps {
                app.give_up_saving();
            }
            self.feeds.give_up();
        }
    }
}

/// The documents that are in, among the windows held.
fn apps_in<'a>(
    held: &'a mut [(ViewportId, MutexGuard<'_, Pane>)],
) -> Vec<(ViewportId, &'a mut NoidoApp)> {
    (held.iter_mut())
        .filter_map(|(id, pane)| Some((*id, pane.app()?)))
        .collect()
}

/// The app on macOS: every document window, and what feeds them.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct Shell {
    open_doc: OpenDoc,
    spawn: Spawn,
    look_up: LookUp,
    look_up_wait: Duration,
    close_wait: Duration,
    retry_wait: Duration,
    list_wait: Duration,
    /// Every window's pane, for [`Shell::saver`].
    panes: Arc<Mutex<Panes>>,
    /// Documents loading on workers, by real path as far as it is known.
    loading: Vec<(PathBuf, Loading)>,
    /// Loads started so far, to tell them apart.
    loads: u64,
    requests: Requests,
    received: mpsc::Receiver<Request>,
    windows: Windows<Window>,
    /// Finder's opens.
    incoming: Option<Incoming>,
    /// The native menu's commands.
    menu: Option<TakeMenu>,
    say_document: Option<SayDocument>,
    unhide: Option<Unhide>,
    theme: Option<crate::theme::Live>,
    /// Where the settings and presets are saved, for quitting.
    feeds: Feeds,
    /// Root frames run so far, up to [`HIDE_FRAMES`].
    frames: u32,
    /// The documents open at the last quit.
    open_at_quit: Option<Vec<PathBuf>>,
    /// Where the open documents are kept, to reopen at the next start,
    /// and the recently opened ones.
    open_list: Option<noido_state::Store>,
    /// The recently opened files, newest first, without the `gone` ones.
    recent: Vec<PathBuf>,
    /// The recent files that weren't there when last looked for.
    gone: Vec<PathBuf>,
    /// How often they were looked for.
    looks: u64,
    /// Whether to show the Open panel once launching has settled.
    start_panel: StartPanel,
    /// The document asked for last (not restored), by path:
    /// restored windows stay behind it.
    requested: Option<PathBuf>,
    /// The quit went ahead with changes that couldn't be saved, and that
    /// was said: they aren't tried once more on the way out.
    left_unsaved: Arc<AtomicBool>,
    /// [`Shell::saver`] was last called in the middle of a frame, and saved
    /// nothing.
    saver_skipped: Arc<AtomicBool>,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl Shell {
    /// A shell with no windows. `requests` is the channel windows ask it
    /// through; sending on it wakes the root.
    pub fn new(
        ctx: &egui::Context,
        open_doc: OpenDoc,
        requests: (mpsc::Sender<Request>, mpsc::Receiver<Request>),
    ) -> Shell {
        let (tx, received) = requests;
        Shell {
            open_doc,
            spawn: on_a_thread(),
            #[allow(clippy::disallowed_methods, reason = "called on a thread of its own")]
            look_up: Arc::new(Windows::<Window>::canonical),
            look_up_wait: LOOK_UP_WAIT,
            close_wait: CLOSE_WAIT,
            retry_wait: RETRY_WAIT,
            list_wait: LIST_WAIT,
            panes: Arc::default(),
            loading: Vec::new(),
            loads: 0,
            requests: Requests::new(tx, root_waker(ctx)),
            received,
            windows: Windows::new(),
            incoming: None,
            menu: None,
            say_document: None,
            unhide: None,
            theme: None,
            feeds: Feeds::default(),
            frames: 0,
            open_at_quit: None,
            open_list: None,
            recent: Vec::new(),
            gone: Vec::new(),
            looks: 0,
            start_panel: StartPanel::default(),
            requested: None,
            left_unsaved: Arc::default(),
            saver_skipped: Arc::default(),
        }
    }

    /// Runs loads with `spawn` instead of on threads of their own.
    #[cfg(test)]
    fn with_spawn(mut self, spawn: Spawn) -> Self {
        self.spawn = spawn;
        self
    }

    /// Opens what Finder sends.
    pub fn with_incoming(mut self, incoming: Incoming) -> Self {
        self.incoming = Some(incoming);
        self
    }

    /// Carries out the native menu's commands.
    pub fn with_menu(mut self, take: TakeMenu) -> Self {
        self.menu = Some(take);
        self
    }

    /// Tells `say` whether the window in focus shows its document.
    pub fn with_document_said(mut self, say: SayDocument) -> Self {
        self.say_document = Some(say);
        self
    }

    /// Has `unhide` show the app, if it is hidden, before it asks something.
    pub fn with_unhide(mut self, unhide: Unhide) -> Self {
        self.unhide = Some(unhide);
        self
    }

    /// Shows the Open panel once launching has settled, unless a document
    /// was asked to open by then: for an app opened with no document.
    pub fn with_open_panel_at_start(mut self) -> Self {
        self.start_panel = StartPanel::wanted();
        self
    }

    /// Keeps the open documents in `store` at every quit, and the
    /// recently opened ones as they open.
    pub fn with_open_list(mut self, store: noido_state::Store) -> Self {
        self.open_list = Some(store);
        self.load_recent();
        #[cfg(target_os = "macos")]
        noido_macos::set_recent(&recent_entries(&self.recent));
        self
    }

    /// Opens what later launches hand over. Before [`Shell::requests`] is
    /// asked for or a window made: those keep a copy.
    pub fn with_app_requests(mut self, requests: AppRequests) -> Self {
        self.requests.app_requests = Some(requests);
        self
    }

    /// Follows the OS theme for every window.
    pub fn with_theme(mut self, live: crate::theme::Live) -> Self {
        self.theme = Some(live);
        self
    }

    /// Has quitting wait for what `feeds` are writing. Before
    /// [`Shell::saver`] is asked for: that keeps a copy.
    pub fn with_feeds(mut self, feeds: Feeds) -> Self {
        self.feeds = feeds;
        self
    }

    /// Where to ask the shell things from outside a window (Ctrl-C).
    pub fn requests(&self) -> Requests {
        self.requests.clone()
    }

    /// The documents open or opening in a window, in open order; not one
    /// whose window says that it can't be opened.
    pub fn open_paths(&self) -> Vec<PathBuf> {
        self.windows
            .iter()
            .zip(self.windows.paths())
            .filter(|((_, window), _)| !lock(&window.pane).is_failed())
            .map(|(_, path)| path)
            .collect()
    }

    /// Carries out `request`.
    pub fn handle(&mut self, ctx: &egui::Context, request: Request) {
        match request {
            Request::Open {
                path,
                target,
                reply,
            } => {
                self.open(ctx, &path, target, reply.map(answerer));
            }
            Request::Unreadable { link, reason } => self.unreadable(ctx, link, reason),
            Request::Resolved { load, real } => self.resolved(ctx, load, real),
            Request::Loaded(loaded) => self.loaded(ctx, loaded),
            // An earlier look may end after a later one.
            Request::RecentGone { look, gone } => {
                if look == self.looks {
                    self.gone = gone;
                    self.offer_recent();
                    self.show_recent(ctx);
                }
            }
            Request::OpenPanel => {
                let requests = self.requests.clone();
                crate::open::pick_document(
                    None,
                    None,
                    Arc::new(move |path| {
                        requests.send(Request::Open {
                            path: path.to_path_buf(),
                            target: None,
                            reply: None,
                        });
                    }),
                );
            }
            Request::Quit => {
                let unsaved = self.save_all();
                self.quit_or_ask(ctx, unsaved);
            }
            Request::QuitAnyway => {
                let unsaved = self.save_again();
                self.leave_unsaved(unsaved);
                self.quit(ctx);
            }
            Request::QuitNow => self.quit(ctx),
            Request::ClearRecent => {
                if let Some(store) = &self.open_list
                    && let Err(e) = store.clear_recent()
                {
                    eprintln!("noido: cannot clear the recent files: {e}");
                }
                self.recent.clear();
                self.show_recent(ctx);
                #[cfg(target_os = "macos")]
                noido_macos::clear_recent();
            }
            Request::Closed(id) => match self.save_window(id) {
                Some(unsaved) if unsaved.lost => {
                    let unsaved = vec![(id, unsaved)];
                    self.ask(ctx, Leaving::Window, unsaved, Request::CloseAnyway(id));
                }
                Some(unsaved) => {
                    eprintln!("noido: {unsaved}");
                    self.close(ctx, id);
                }
                None => self.close(ctx, id),
            },
            Request::CloseAnyway(id) => {
                if let Some(unsaved) = self.save_window(id) {
                    eprintln!("noido: {unsaved}");
                }
                self.close(ctx, id);
            }
        }
    }

    /// Saves the document in the window `id`, about to close: why that
    /// can't be done.
    fn save_window(&self, id: ViewportId) -> Option<Unsaved> {
        let (_, window) = self.windows.iter().find(|(i, _)| *i == id)?;
        lock(&window.pane).app()?.save_or_why(Some(self.close_wait))
    }

    /// Drops the window `id`, whose document is saved, or given up.
    fn close(&mut self, ctx: &egui::Context, id: ViewportId) {
        if self.windows.remove(id).is_some() {
            self.give_up(id);
            paint_root(ctx);
        }
    }

    /// Quits if none of the reader's work is among what is `unsaved`, else
    /// asks about the documents where it is.
    fn quit_or_ask(&mut self, ctx: &egui::Context, unsaved: Vec<(ViewportId, Unsaved)>) {
        if unsaved.iter().any(|(_, unsaved)| unsaved.lost) {
            let lost = unsaved.into_iter().filter(|(_, unsaved)| unsaved.lost);
            self.ask(ctx, Leaving::App, lost.collect(), Request::QuitAnyway);
        } else {
            self.leave_unsaved(unsaved);
            self.quit(ctx);
        }
    }

    /// Saves every document and ends the app.
    fn quit(&mut self, ctx: &egui::Context) {
        self.shut_down();
        paint_root(ctx);
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
    }

    /// [`Saving::save_all`] for every window.
    fn save_all(&self) -> Vec<(ViewportId, Unsaved)> {
        self.saving(|saving| saving.save_all())
    }

    /// [`Saving::save_again`] for every window.
    fn save_again(&self) -> Vec<(ViewportId, Unsaved)> {
        self.saving(|saving| saving.save_again())
    }

    /// [`Saving::leave`] for every window.
    fn leave_unsaved(&self, unsaved: Vec<(ViewportId, Unsaved)>) {
        self.saving(|saving| saving.leave(unsaved));
    }

    /// Runs `act` on what is saved before quitting.
    fn saving<T>(&self, act: impl FnOnce(&mut Saving) -> T) -> T {
        let windows = self.windows.iter();
        let mut held: Vec<_> = windows.map(|(id, w)| (id, lock(&w.pane))).collect();
        act(&mut Saving {
            apps: apps_in(&mut held),
            feeds: &self.feeds,
            retry_wait: self.retry_wait,
            left_unsaved: &self.left_unsaved,
        })
    }

    /// Saves every document, for macOS asking noido to quit, which happens
    /// between the shell's frames: whether it may quit, as none of the
    /// reader's work would be lost. It tries as
    /// [`Saving::save_all`] does.
    pub fn saver(&self) -> impl Fn() -> bool + Send + Sync + 'static {
        let (panes, retry_wait) = (self.panes.clone(), self.retry_wait);
        let feeds = self.feeds.clone();
        let (skipped, left_unsaved) = (self.saver_skipped.clone(), self.left_unsaved.clone());
        move || {
            skipped.store(false, Ordering::SeqCst);
            let panes: Vec<_> = (lock(&panes).iter())
                .filter_map(|(id, pane)| Some((*id, pane.upgrade()?)))
                .collect();
            let mut held = Vec::new();
            for (id, pane) in &panes {
                match pane.try_lock() {
                    Ok(pane) => held.push((*id, pane)),
                    Err(TryLockError::Poisoned(pane)) => held.push((*id, pane.into_inner())),
                    // In the middle of a frame: the shell sees to it after.
                    Err(TryLockError::WouldBlock) => {
                        skipped.store(true, Ordering::SeqCst);
                        return false;
                    }
                }
            }
            let mut saving = Saving {
                apps: apps_in(&mut held),
                feeds: &feeds,
                retry_wait,
                left_unsaved: &left_unsaved,
            };
            let unsaved = saving.save_all();
            if unsaved.iter().any(|(_, unsaved)| unsaved.lost) {
                return false;
            }
            // noido quits now.
            saving.leave(unsaved);
            true
        }
    }

    /// Runs `act` on every document that is in.
    #[cfg(test)]
    fn each_app(&self, act: impl Fn(&mut NoidoApp)) {
        for (_, window) in self.windows.iter() {
            if let Some(app) = lock(&window.pane).app() {
                act(app);
            }
        }
    }

    fn has_left_unsaved(&self) -> bool {
        self.left_unsaved.load(Ordering::SeqCst)
    }

    /// Asks whether to leave `unsaved` behind, and sends `anyway` if so. One
    /// window asks, for all of them: the one in use if it is concerned. A
    /// question still open in any window is over.
    fn ask(
        &self,
        ctx: &egui::Context,
        leaving: Leaving,
        unsaved: Vec<(ViewportId, Unsaved)>,
        anyway: Request,
    ) {
        // The app goes on until the answer, and so do its launches.
        if let Some(launches) = &self.requests.app_requests {
            launches.stay();
        }
        for (id, window) in self.windows.iter() {
            if let Some(app) = lock(&window.pane).app() {
                app.stop_asking();
            }
            ctx.request_repaint_of(id);
        }
        let concerned = unsaved.iter().map(|(id, _)| *id);
        let Some(id) = concerned
            .clone()
            .find(|id| focused(ctx, *id))
            .or(concerned.clone().next())
        else {
            return;
        };
        let requests = self.requests.clone();
        let anyway = Mutex::new(Some(anyway));
        let question = Question::new(
            leaving,
            unsaved.into_iter().map(|(_, unsaved)| unsaved).collect(),
            move || {
                if let Some(anyway) = lock(&anyway).take() {
                    requests.send(anyway);
                }
            },
        );
        self.show_in(ctx, id, |pane, _| {
            if let Some(app) = pane.app() {
                app.ask(question);
            }
        });
        // A window of a hidden app doesn't take the focus.
        if let Some(unhide) = &self.unhide {
            unhide();
        }
        self.forward(ctx, id, None);
        // Nor can an app that isn't in front bring itself there: a quit
        // from the Dock would seem to do nothing. The Dock's icon bounces
        // until noido is in front.
        ctx.send_viewport_cmd_to(
            id,
            ViewportCommand::RequestUserAttention(egui::UserAttentionType::Critical),
        );
    }

    /// Forgets the load for the window `id`, closed before its document
    /// was open, and says so to who waits for it. The read itself runs on;
    /// what comes of it is dropped.
    fn give_up(&mut self, id: ViewportId) {
        let given_up = |(_, loading): &(PathBuf, Loading)| loading.window == id;
        let Some(at) = self.loading.iter().position(given_up) else {
            return;
        };
        let (path, loading) = self.loading.remove(at);
        let message = format!("{}: {GIVEN_UP}", path.display());
        for mut answer in loading.waiting.into_iter().flatten() {
            answer(Answer::Failed(message.clone()));
        }
    }

    /// Carries out the menu's `command`.
    pub fn menu(&mut self, ctx: &egui::Context, command: MenuCommand) {
        let action = match command {
            MenuCommand::Open => {
                self.requests.send(Request::OpenPanel);
                return;
            }
            // A window, if only a minimized one, AppKit brings back itself.
            MenuCommand::Reopen => {
                if self.windows.is_empty() {
                    self.requests.send(Request::OpenPanel);
                }
                return;
            }
            MenuCommand::Settings => noido_core::Action::OpenSettings,
            MenuCommand::EditPresets => noido_core::Action::EditPresets,
            MenuCommand::DocumentInfo => noido_core::Action::ShowDocumentInfo,
            MenuCommand::ClearRecent => {
                self.handle(ctx, Request::ClearRecent);
                return;
            }
            MenuCommand::Quit => {
                // The saver tried twice by now, and what hangs hangs. But
                // it did nothing if it came in the middle of a frame.
                let unsaved = if self.saver_skipped.load(Ordering::SeqCst) {
                    self.save_all()
                } else {
                    self.save_again()
                };
                self.quit_or_ask(ctx, unsaved);
                return;
            }
        };
        let Some((id, window)) = self.windows.iter().find(|(id, _)| focused(ctx, *id)) else {
            return;
        };
        // In the window's own frame, where its keys are carried out too.
        if let Some(app) = lock(&window.pane).app() {
            app.queue(action);
        }
        ctx.request_repaint_of(id);
    }

    /// Opens `path` in a new window, or brings forward the window that has
    /// it, and says how it went to `answer`. The window comes at once, and
    /// the document loads on a worker; `answer` is told both times.
    /// An open of a file still loading waits for that load.
    pub fn open(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
        target: Option<Target>,
        answer: Option<Answerer>,
    ) {
        let found = self.find_file(path);
        self.open_found(ctx, path, found, target, answer);
    }

    /// Says in a window that `link` can't be opened, and the `reason`; in
    /// the one it has, if it was tried before. The window is kept under the
    /// link's text, as another is under its path: a real path starts with
    /// `/`, so it isn't taken for one.
    fn unreadable(&mut self, ctx: &egui::Context, link: OsString, reason: String) {
        eprintln!("noido: {reason}");
        // Asked for by the reader, like a document.
        self.start_panel.opened();
        let link = PathBuf::from(link);
        self.requested = Some(link.clone());
        if let Some(id) = self.windows.find(&link) {
            self.forward(ctx, id, None);
            return;
        }
        let pane = Pane::failed(reason, Some(self.requests.clone()));
        let [width, height] = crate::MIN_WINDOW_SIZE;
        let window = Window {
            title: "noido".to_owned(),
            ..Window::new(
                "noido",
                pane,
                Activation::default(),
                Some(Frame::sized(width, height)),
                Opens::InFront,
            )
        };
        self.insert(ctx, Windows::<Window>::id_for(&link), link, window);
    }

    /// Asks for the real path of `path`, off the main thread.
    fn ask_real(&self, path: &Path) -> mpsc::Receiver<PathBuf> {
        let (tx, real) = mpsc::channel();
        let (look_up, path) = (self.look_up.clone(), path.to_path_buf());
        std::thread::spawn(move || tx.send(look_up(&path)));
        real
    }

    /// Where `path` is, waiting a moment for its real path.
    fn find_file(&self, path: &Path) -> Found {
        let real = self.ask_real(path);
        found_by(path, real, Instant::now() + self.look_up_wait)
    }

    /// Where each of `paths` is, in their order, waiting for all their real
    /// paths no longer than for one.
    fn find_files(&self, paths: &[&Path]) -> Vec<Found> {
        // All are asked for before the first is waited for.
        let asked: Vec<_> = paths.iter().map(|path| self.ask_real(path)).collect();
        let end = Instant::now() + self.look_up_wait;
        let asked = paths.iter().zip(asked);
        asked
            .map(|(path, real)| found_by(path, real, end))
            .collect()
    }

    /// [`handle`](Self::handle) for `requests` that came together: the files
    /// to open are looked up side by side.
    fn handle_all(&mut self, ctx: &egui::Context, requests: Vec<Request>) {
        let paths = requests.iter().filter_map(|request| match request {
            Request::Open { path, .. } => Some(path.as_path()),
            _ => None,
        });
        let mut found = self.find_files(&paths.collect::<Vec<_>>()).into_iter();
        for request in requests {
            match request {
                Request::Open {
                    path,
                    target,
                    reply,
                } => {
                    let found = found.next().expect("one for each file to open");
                    self.open_found(ctx, &path, found, target, reply.map(answerer));
                }
                other => self.handle(ctx, other),
            }
        }
    }

    /// [`Shell::open`] for a `path` already looked up.
    fn open_found(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
        found: Found,
        target: Option<Target>,
        mut answer: Option<Answerer>,
    ) {
        // Counts from when the load starts: a big file doesn't let the
        // Open panel come up while it loads.
        self.start_panel.opened();
        self.requested = Some(found.path.clone());
        let window = self.windows.find(&found.path);
        if let Some(at) = self.loading_at(&found.path) {
            let loading = &mut self.loading[at].1;
            if let Some(answer) = &mut answer {
                answer(Answer::Opening { pid: None });
            }
            loading.waiting.push(answer);
            // One restored at the start is the reader's own from here on.
            loading.panel_before = None;
            // A new window comes in front by itself.
            match window {
                Some(id) => self.forward(ctx, id, target),
                None => {
                    let (known, loading) = &self.loading[at];
                    let (id, known) = (loading.window, known.clone());
                    self.insert_opening(ctx, path, id, known);
                    self.request(id, target);
                }
            }
            return;
        }
        let id = match window {
            Some(id) if self.reopen(id) => {
                self.forward(ctx, id, None);
                id
            }
            Some(id) => {
                self.forward(ctx, id, target);
                if let Some(mut answer) = answer {
                    answer(Answer::Forward { pid: None });
                }
                return;
            }
            None => {
                let id = Windows::<Window>::id_for(&found.path);
                self.insert_opening(ctx, path, id, found.path.clone());
                id
            }
        };
        if let Some(answer) = &mut answer {
            answer(Answer::Opening { pid: None });
        }
        self.start_load(path, found, id, target, answer, None);
    }

    /// Which load is for the file at `path`.
    fn loading_at(&self, path: &Path) -> Option<usize> {
        let window = self.windows.find(path);
        let window = window.unwrap_or_else(|| Windows::<Window>::id_for(path));
        self.loading
            .iter()
            .position(|(p, loading)| p == path || loading.window == window)
    }

    /// Has the window `id` wait for its document again, if that couldn't
    /// be opened; whether it couldn't.
    fn reopen(&self, id: ViewportId) -> bool {
        let Some((_, window)) = self.windows.iter().find(|(i, _)| *i == id) else {
            return false;
        };
        let mut pane = lock(&window.pane);
        let failed = pane.is_failed();
        if failed {
            pane.reopen();
        }
        failed
    }

    /// Starts loading `path` on a worker, for the window `window`.
    /// `panel_before` is for a document restored at the start.
    fn start_load(
        &mut self,
        path: &Path,
        found: Found,
        window: ViewportId,
        target: Option<Target>,
        answer: Option<Answerer>,
        panel_before: Option<bool>,
    ) {
        self.loads += 1;
        let id = self.loads;
        self.loading.push((
            found.path.clone(),
            Loading {
                id,
                window,
                target: target.clone(),
                waiting: vec![answer],
                panel_before,
            },
        ));
        let open_doc = self.open_doc.clone();
        let requests = self.requests.clone();
        let path = path.to_path_buf();
        (self.spawn)(Box::new(move || {
            // Before the read, which takes longer.
            let mut real = found.path;
            if let Some(Ok(found)) = found.later.map(|later| later.recv())
                && found != real
            {
                real = found.clone();
                requests.send(Request::Resolved {
                    load: id,
                    real: found,
                });
            }
            let app = load_guarded(&open_doc, &path, &real, target, window);
            requests.send(Request::Loaded(Box::new(Loaded { id, app })));
        }));
    }

    /// The file of the load `load` turned out to be `real`. One that has a
    /// window already, or is loading for one, comes forward there, and this
    /// load is dropped; a window that couldn't open it gives way to this
    /// one, and so does a restored document still without a window.
    fn resolved(&mut self, ctx: &egui::Context, load: u64, real: PathBuf) {
        let Some(at) = self.loading.iter().position(|(_, l)| l.id == load) else {
            return;
        };
        let (_, mut ours) = self.loading.remove(at);
        let shown = self.windows.iter().any(|(id, _)| id == ours.window);
        let theirs = self.windows.find(&real).filter(|id| *id != ours.window);
        let failed = theirs.filter(|id| {
            let mut windows = self.windows.iter();
            windows.any(|(i, w)| i == *id && lock(&w.pane).is_failed())
        });
        let loading = self.loading_at(&real);
        if let Some(theirs) = theirs.filter(|_| failed.is_none()) {
            if !shown {
                return;
            }
            let window = self.windows.remove(ours.window);
            paint_root(ctx);
            let asked = window.and_then(|window| lock(&window.pane).wanted());
            self.requested = Some(real);
            self.forward(ctx, theirs, asked.or(ours.target));
            match loading {
                Some(at) => self.loading[at].1.waiting.append(&mut ours.waiting),
                None => {
                    for mut answer in ours.waiting.into_iter().flatten() {
                        answer(Answer::Forward { pid: None });
                    }
                }
            }
            return;
        }
        if let Some(failed) = failed {
            self.windows.remove(failed);
            paint_root(ctx);
        }
        if let Some(theirs) = loading {
            if !shown {
                return;
            }
            self.loading.remove(theirs);
        }
        self.windows.settle(ours.window, &real);
        self.loading.push((real, ours));
    }

    /// Puts a finished load in its window, the document or why it can't be
    /// opened, and tells everyone who asked for it. A document restored at
    /// the start gets its window here, or none if it failed.
    fn loaded(&mut self, ctx: &egui::Context, loaded: Box<Loaded>) {
        let Some(at) = self.loading.iter().position(|(_, l)| l.id == loaded.id) else {
            return;
        };
        let (path, loading) = self.loading.remove(at);
        let window = self.windows.find(&path);
        match loaded.app {
            Ok(app) => {
                match window {
                    Some(id) => self.show_in(ctx, id, |pane, shell| pane.fill(shell.dressed(app))),
                    None => self.insert_restored(ctx, loading.window, path.clone(), app),
                }
                // A document the reader opened, not one restored at the
                // start: those were opened before.
                if loading.panel_before.is_none() {
                    self.note_recent(ctx, &path);
                }
                for (n, answer) in loading.waiting.into_iter().enumerate() {
                    if let Some(mut answer) = answer {
                        answer(match n {
                            0 => Answer::Opened { pid: None },
                            _ => Answer::Forward { pid: None },
                        });
                    }
                }
            }
            Err(e) => {
                let mut unanswered = false;
                for answer in loading.waiting {
                    match answer {
                        Some(mut answer) => answer(Answer::Failed(e.clone())),
                        None => unanswered = true,
                    }
                }
                if unanswered {
                    eprintln!("noido: {e}");
                }
                if let Some(id) = window {
                    self.show_in(ctx, id, |pane, _| pane.fail(e));
                }
                if let Some(before) = loading.panel_before
                    && self.windows.is_empty()
                    && self.loading.is_empty()
                    && let Some(wait) = self.start_panel.restore(before, Instant::now())
                {
                    self.wake_after(wait);
                }
            }
        }
    }

    /// Changes what the window `id` shows.
    fn show_in(&self, ctx: &egui::Context, id: ViewportId, change: impl FnOnce(&mut Pane, &Self)) {
        if let Some((_, window)) = self.windows.iter().find(|(i, _)| *i == id) {
            let mut pane = lock(&window.pane);
            change(&mut pane, self);
            ctx.request_repaint_of(id);
        }
    }

    /// Has the window `id` go to `target`, once its document is open.
    fn request(&self, id: ViewportId, target: Option<Target>) {
        if let Some((_, window)) = self.windows.iter().find(|(i, _)| *i == id) {
            window.activation.request(target);
        }
    }

    /// Brings the window `id` forward, going to `target`.
    fn forward(&self, ctx: &egui::Context, id: ViewportId, target: Option<Target>) {
        self.request(id, target);
        // An occluded or minimized window gets no frames, so it cannot
        // come forward by itself: the shell brings it.
        ctx.send_viewport_cmd_to(id, ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd_to(id, ViewportCommand::Focus);
    }

    /// How the window of a restored document opens: behind the document
    /// asked for last, while that has a window.
    fn restored_opens(&self) -> Opens {
        self.requested
            .as_ref()
            .and_then(|requested| self.windows.find(requested))
            .map_or(Opens::InFront, Opens::Behind)
    }

    /// Puts up the window `id` of `path`, `found` there, whose document is
    /// still to load, at the place it had when the document was last open.
    fn insert_opening(&mut self, ctx: &egui::Context, path: &Path, id: ViewportId, found: PathBuf) {
        let name = name_of(path);
        // The states know real paths, and this may not be one yet. At worst
        // the folded one is another file's: a place is all it gives.
        let store = self.open_list.as_ref();
        #[allow(
            clippy::disallowed_methods,
            reason = "on the window thread, for a small file of noido's own, or a few"
        )]
        let frame = store.and_then(|store| store.frame_for(&folded(&found)));
        let activation = Activation::default();
        let pane = Pane::opening(
            name.clone(),
            activation.clone(),
            Some(self.requests.clone()),
            frame,
        );
        let window = Window::new(&name, pane, activation, frame, Opens::InFront);
        self.insert(ctx, id, found, window);
    }

    /// Puts `app`, a document restored at the start, in a new window.
    fn insert_restored(
        &mut self,
        ctx: &egui::Context,
        id: ViewportId,
        path: PathBuf,
        app: NoidoApp,
    ) {
        let opens = self.restored_opens();
        let frame = app.window_frame();
        let activation = Activation::default();
        let name = app.name().to_owned();
        let app = self.dressed(app).with_activation(activation.clone());
        let pane = Pane::document(app);
        let window = Window::new(&name, pane, activation, frame, opens);
        self.insert(ctx, id, path, window);
    }

    /// `app` with what every document's window gets from the shell.
    fn dressed(&self, app: NoidoApp) -> NoidoApp {
        let mut app = app.with_requests(self.requests.clone());
        app.set_recent(self.recent.clone());
        app
    }

    /// Adds `window`, and has the root show it.
    fn insert(&mut self, ctx: &egui::Context, id: ViewportId, path: PathBuf, window: Window) {
        {
            let mut panes = lock(&self.panes);
            panes.retain(|(_, pane)| pane.strong_count() > 0);
            panes.push((id, Arc::downgrade(&window.pane)));
        }
        self.windows.insert(id, path, window);
        paint_root(ctx);
    }

    /// Tells the launches waiting for an answer that the app is quitting,
    /// saves every window and notes which are open; a document still
    /// loading counts as open. Then waits for the writes to land: the
    /// process may end as soon as this returns. What can't be saved is said
    /// on stderr: this is past asking. Some quits come here twice; with
    /// something left unsaved, the disk may hang, and is waited for once.
    #[allow(
        clippy::disallowed_methods,
        reason = "on the window thread: quitting waits for the saves"
    )]
    fn shut_down(&mut self) {
        if let Some(requests) = &self.requests.app_requests {
            requests.quit();
        }
        let waiting = self.loading.iter_mut().flat_map(|(_, l)| &mut l.waiting);
        for mut answer in waiting.filter_map(Option::take) {
            answer(Answer::Quitting);
        }
        if self.has_left_unsaved() && self.open_at_quit.is_some() {
            return;
        }
        if !self.has_left_unsaved() {
            let unsaved = self.save_all();
            self.leave_unsaved(unsaved);
        }
        let mut open = self.open_paths();
        // The restored ones among them have no window yet.
        for (path, _) in &self.loading {
            if !open.contains(path) {
                open.push(path.clone());
            }
        }
        self.record_open(open);
        if let Some(store) = &self.open_list {
            if self.has_left_unsaved() {
                // Given up, it waits for nothing by itself.
                store.flush_within(self.list_wait);
            } else {
                store.flush();
            }
        }
    }

    /// Puts `path` at the front of the recently opened files, and tells
    /// the windows and, on macOS, the system.
    #[allow(
        clippy::disallowed_methods,
        reason = "on the window thread, for a small file of noido's own"
    )]
    fn note_recent(&mut self, ctx: &egui::Context, path: &Path) {
        let Some(store) = &self.open_list else {
            return;
        };
        if let Err(e) = store.note_recent(path) {
            eprintln!("noido: cannot save the recent files: {e}");
        }
        self.gone.retain(|gone| gone != path);
        self.load_recent();
        self.show_recent(ctx);
        #[cfg(target_os = "macos")]
        noido_macos::note_recent(path);
    }

    /// Reads the recent files, and has a worker look for them: on a share
    /// that takes a while.
    fn load_recent(&mut self) {
        self.offer_recent();
        let Some(store) = &self.open_list else {
            return;
        };
        #[allow(
            clippy::disallowed_methods,
            reason = "on the window thread, for a small file of noido's own"
        )]
        let mut recent = store.recent();
        if recent.is_empty() {
            return;
        }
        self.looks += 1;
        let look = self.looks;
        let requests = self.requests.clone();
        (self.spawn)(Box::new(move || {
            #[allow(clippy::disallowed_methods, reason = "on a worker")]
            recent.retain(|path| !path.exists());
            requests.send(Request::RecentGone { look, gone: recent });
        }));
    }

    /// Takes the recent files as last saved, without the ones gone.
    #[allow(
        clippy::disallowed_methods,
        reason = "on the window thread, for a small file of noido's own"
    )]
    fn offer_recent(&mut self) {
        if let Some(store) = &self.open_list {
            self.recent = store.recent();
            self.recent.retain(|path| !self.gone.contains(path));
        }
    }

    /// Hands the recent files to every window, and to the system on
    /// macOS.
    fn show_recent(&mut self, ctx: &egui::Context) {
        for (id, window) in self.windows.iter() {
            if let Some(app) = lock(&window.pane).app() {
                app.set_recent(self.recent.clone());
            }
            ctx.request_repaint_of(id);
        }
        #[cfg(target_os = "macos")]
        noido_macos::set_recent(&recent_entries(&self.recent));
    }

    /// Keeps the documents open at a quit, to reopen on the next start.
    fn record_open(&mut self, paths: Vec<PathBuf>) {
        if let Some(store) = &self.open_list
            && let Err(e) = store.save_open(&paths)
        {
            eprintln!("noido: cannot save the open documents: {e}");
        }
        self.open_at_quit = Some(paths);
    }

    /// Opens the documents left open at the last quit, `restored`, in the
    /// order they were in, and the one the launch `named`: that one has its
    /// window at once, and says there if it can't be opened.
    pub fn open_at_start(
        &mut self,
        ctx: &egui::Context,
        restored: Vec<PathBuf>,
        named: Option<(PathBuf, Option<Target>, Answerer)>,
    ) {
        let mut named = named.map(|named| (self.find_file(&named.0), named));
        for path in restored {
            match named.take_if(|(found, _)| found.path == path) {
                Some((found, (path, target, answer))) => {
                    self.open_found(ctx, &path, found, target, Some(answer));
                }
                None => self.open_all_quietly(&[path]),
            }
        }
        if let Some((found, (path, target, answer))) = named {
            self.open_found(ctx, &path, found, target, Some(answer));
        }
    }

    /// Starts loading `paths`, as documents restored at the start; their
    /// windows come in the order they finish, behind a document asked
    /// for meanwhile (the one a launch names, Finder's). One that fails to open is
    /// reported and skipped. They count as opened for the Open panel
    /// while they load, and after only if one did open.
    fn open_all_quietly(&mut self, paths: &[PathBuf]) {
        let before = self.start_panel.wanted;
        for path in paths {
            self.start_panel.opened();
            if self.windows.find(path).is_none() && self.loading_at(path).is_none() {
                // Saved by its real path, which it most likely still has.
                let found = Found {
                    path: path.clone(),
                    later: Some(self.ask_real(path)),
                };
                let window = Windows::<Window>::id_for(path);
                self.start_load(path, found, window, None, None, Some(before));
            }
        }
    }

    /// Takes in what has arrived from outside and from the windows.
    fn receive(&mut self, ctx: &egui::Context) {
        let mut arrived = Vec::new();
        if let Some(incoming) = &mut self.incoming {
            for arg in (incoming.take)() {
                match noido_core::parse_argument(&arg) {
                    Ok(opening) => arrived.push(Request::Open {
                        path: opening.path,
                        target: opening.target,
                        reply: None,
                    }),
                    Err(reason) => arrived.push(Request::Unreadable { link: arg, reason }),
                }
            }
        }
        let commands = self.menu.as_mut().map(|take| take()).unwrap_or_default();
        for command in commands {
            self.menu(ctx, command);
        }
        if let Some(requests) = &self.requests.app_requests {
            for (request, reply) in requests.take() {
                arrived.push(Request::Open {
                    path: request.path,
                    target: request.target,
                    reply: Some(reply),
                });
            }
        }
        self.handle_all(ctx, arrived);
        // Until none is left: a load that finishes at once sends its
        // result while this runs.
        while let Ok(request) = self.received.try_recv() {
            self.handle(ctx, request);
        }
    }

    /// Asks for the Open panel once launching has settled at `now`, if
    /// the app was opened with no document and none has come since; the
    /// first call is when launching finished.
    fn settle_start(&mut self, now: Instant) {
        if self.start_panel.launched(now) {
            self.wake_after(START_QUIET);
        }
        if self.start_panel.due(now) {
            self.requests.send(Request::OpenPanel);
        }
    }

    /// Wakes the root after `wait`: the hidden root runs only when woken.
    fn wake_after(&self, wait: Duration) {
        let wake = self.requests.wake.clone();
        std::thread::spawn(move || {
            std::thread::sleep(wait);
            wake();
        });
    }

    /// Shows every window, as a deferred viewport of the root.
    fn show_windows(&self, ctx: &egui::Context) {
        for (id, window) in self.windows.iter() {
            let pane = window.pane.clone();
            let requests = self.requests.clone();
            let hand_focus = window.hand_focus.clone();
            let say_document = self.say_document.clone();
            let mut builder = crate::own_title_bar(crate::frame::window_builder(
                ViewportBuilder::default().with_title(window.title.clone()),
                window.opens_at,
            ));
            if !window.active {
                builder = builder.with_active(false);
            }
            ctx.show_viewport_deferred(id, builder, move |ui, _class| {
                // egui does not hand out the window, so each pass gives
                // the windows that have none yet their toolbar; the first
                // pass after a window is made does it.
                #[cfg(target_os = "macos")]
                {
                    noido_macos::unify_title_bars();
                    // Once for the app; here, on its main thread, it runs.
                    noido_macos::leave_out_moves_while_pressed();
                }
                // On the first frame the window is up, in front. Not to a
                // window gone meanwhile: eframe would make it again.
                if let Some(to) = lock(&hand_focus).take()
                    && ui.ctx().input(|i| i.raw.viewports.contains_key(&to))
                {
                    ui.ctx().send_viewport_cmd_to(to, ViewportCommand::Focus);
                }
                if ui.ctx().input(|i| i.viewport().close_requested()) {
                    requests.send(Request::Closed(id));
                }
                let mut pane = lock(&pane);
                // A window that gains the focus gets a frame, and so does
                // one whose document is there or can't be opened.
                if let Some(say) = &say_document
                    && focused(ui.ctx(), id)
                {
                    say(pane.app().is_some());
                }
                pane.logic_pass(ui.ctx());
                pane.show(ui, None);
            });
        }
    }
}

impl eframe::App for Shell {
    /// The root's pass: it runs only when woken, so everything that feeds
    /// the shell wakes the root.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.frames < HIDE_FRAMES {
            self.frames += 1;
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Visible(false));
        }
        if let Some(live) = &mut self.theme
            && live.poll(ctx)
        {
            for (id, _) in self.windows.iter() {
                ctx.request_repaint_of(id);
            }
        }
        self.receive(ctx);
        self.settle_start(Instant::now());
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show_windows(ui.ctx());
    }

    /// Quit from anywhere ends here: Close to the root, AppKit's
    /// `terminate:`.
    fn on_exit(&mut self) {
        self.shut_down();
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }
}

/// The file's name, as its window's title bar has it.
pub fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Builds a document's app with `open_doc`. One that panics is a failure
/// like any other: it is answered, and can be tried again.
pub fn load_guarded(
    open_doc: &OpenDoc,
    path: &Path,
    real: &Path,
    target: Option<Target>,
    viewport: ViewportId,
) -> Result<NoidoApp, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        open_doc(path, real, target, viewport)
    }))
    .unwrap_or_else(|_| Err(format!("{}: cannot open the file", path.display())))
}

/// Gives the root a full pass, `ui` included, even while it and every
/// window are hidden: only there are windows shown and dropped. Woken
/// alone, a hidden root runs `logic` only.
fn paint_root(ctx: &egui::Context) {
    ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::RequestPaintWhileHidden);
}

/// Whether the window `id` has the keyboard focus, as of its last frame.
fn focused(ctx: &egui::Context, id: ViewportId) -> bool {
    ctx.input(|i| i.raw.viewports.get(&id).and_then(|info| info.focused)) == Some(true)
}

/// Wakes the root, and so the shell.
fn root_waker(ctx: &egui::Context) -> Arc<dyn Fn() + Send + Sync> {
    let ctx = ctx.clone();
    Arc::new(move || ctx.request_repaint_of(ViewportId::ROOT))
}

fn lock<T>(pane: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    pane.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use eframe::egui::RawInput;
    use noido_state::{DocKey, DocState, Frame, Store};

    use super::*;
    use noido_settings::Settings;

    use crate::app::tests::{blank_app, pin_first_page, settings_of};
    use crate::settings::{Change, Choices, SettingsFeed};

    fn fixture(name: &str) -> PathBuf {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures");
        std::fs::canonicalize(fixtures).unwrap().join(name)
    }

    /// Documents that are blank apps, each saving its state in `store` if
    /// given; a file that doesn't exist fails to open. `loads` counts them.
    /// The windows share the one store, and its writer, as the app's do.
    fn fake_open_doc(store: Option<Store>, loads: Arc<AtomicUsize>) -> OpenDoc {
        Arc::new(move |path, real, target, _id| {
            loads.fetch_add(1, Ordering::SeqCst);
            if !path.exists() {
                return Err(format!("{}: no such file", path.display()));
            }
            let app = blank_app()
                .with_name(path.file_name().unwrap().to_string_lossy().into())
                .opening_at(target);
            Ok(match &store {
                Some(store) => {
                    let (slot, restored) = store.load(DocKey::new(b"x", real));
                    app.with_persistence(store.clone(), slot, restored)
                }
                None => app,
            })
        })
    }

    /// A shell of fake documents whose loads finish at once.
    fn shell_with(ctx: &egui::Context, store: Option<Store>) -> Shell {
        Shell::new(ctx, fake_open_doc(store, Arc::default()), mpsc::channel())
            .with_spawn(Box::new(|job| job()))
    }

    /// Loads waiting for the test to run them.
    type Jobs = Arc<Mutex<Vec<Job>>>;

    /// A shell of fake documents whose loads wait until the test runs
    /// them, and how many loads were made.
    fn held_shell(ctx: &egui::Context) -> (Shell, Jobs, Arc<AtomicUsize>) {
        let jobs: Jobs = Arc::default();
        let loads: Arc<AtomicUsize> = Arc::default();
        let held = jobs.clone();
        let shell = Shell::new(ctx, fake_open_doc(None, loads.clone()), mpsc::channel())
            .with_spawn(Box::new(move |job| held.lock().unwrap().push(job)));
        (shell, jobs, loads)
    }

    /// Runs the waiting load `at` (in start order), as its worker would.
    fn finish(jobs: &Jobs, at: usize) {
        let job = jobs.lock().unwrap().remove(at);
        job();
    }

    /// Where to answer, and how the open went there: that it had begun is
    /// left out.
    fn recorder() -> (Answerer, Arc<Mutex<Vec<Answer>>>) {
        let (mut all, answers) = full_recorder();
        let but_opening = move |answer| {
            if !matches!(answer, Answer::Opening { .. }) {
                all(answer);
            }
        };
        (Box::new(but_opening), answers)
    }

    /// Where to answer, and everything that was answered there.
    fn full_recorder() -> (Answerer, Arc<Mutex<Vec<Answer>>>) {
        let answers: Arc<Mutex<Vec<Answer>>> = Arc::default();
        let into = answers.clone();
        (
            Box::new(move |answer| into.lock().unwrap().push(answer)),
            answers,
        )
    }

    /// Carries out `request` and takes in what it led to, as the root's
    /// next pass would.
    fn handle_now(shell: &mut Shell, ctx: &egui::Context, request: Request) {
        shell.handle(ctx, request);
        shell.receive(ctx);
    }

    fn open(path: PathBuf, target: Option<Target>) -> Request {
        Request::Open {
            path,
            target,
            reply: None,
        }
    }

    /// The commands the context holds for the root.
    fn root_commands(ctx: &egui::Context) -> Vec<ViewportCommand> {
        let output = ctx.run_ui(RawInput::default(), |_| {});
        let commands = output
            .viewport_output
            .get(&ViewportId::ROOT)
            .map(|v| v.commands.clone())
            .unwrap_or_default();
        output.drop_without_applying_deltas();
        commands
    }

    #[test]
    fn opening_a_new_file_adds_a_window_and_answers_opened() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None);
        let path = fixture("text.pdf");
        let (answer, answers) = recorder();
        shell.open(&ctx, &path, None, Some(answer));
        shell.receive(&ctx);
        assert_eq!(*answers.lock().unwrap(), vec![Answer::Opened { pid: None }]);
        assert_eq!(
            shell.open_paths(),
            vec![Windows::<Window>::canonical(&path)]
        );
        let (_, window) = shell.windows.iter().next().unwrap();
        assert_eq!(window.title, "text.pdf — noido");
    }

    #[test]
    fn opening_an_open_file_brings_it_forward() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None);
        handle_now(&mut shell, &ctx, open(fixture("text.pdf"), None));
        // Another spelling of the same file.
        let again = fixture("../fixtures/text.pdf");
        let (answer, answers) = recorder();
        shell.open(&ctx, &again, Some(Target::Page(1)), Some(answer));
        assert_eq!(
            *answers.lock().unwrap(),
            vec![Answer::Forward { pid: None }]
        );
        assert_eq!(shell.open_paths().len(), 1);
        let (id, window) = shell.windows.iter().next().unwrap();
        let request = window.activation.take().unwrap();
        assert_eq!(request.target, Some(Target::Page(1)));
        // A minimized window gets no frames to come forward by itself.
        ctx.set_embed_viewports(false);
        let output = ctx.run_ui(RawInput::default(), |ui| shell.show_windows(ui.ctx()));
        let commands = output.viewport_output[&id].commands.clone();
        output.drop_without_applying_deltas();
        assert!(commands.contains(&ViewportCommand::Minimized(false)));
        assert!(commands.contains(&ViewportCommand::Focus));
    }

    #[test]
    fn a_file_that_fails_answers_failed_and_counts_as_not_open() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None);
        let missing = fixture("missing.pdf");
        let (answer, answers) = recorder();
        shell.open(&ctx, &missing, None, Some(answer));
        shell.receive(&ctx);
        assert!(
            matches!(&answers.lock().unwrap()[..], [Answer::Failed(e)] if e.contains("missing.pdf"))
        );
        handle_now(&mut shell, &ctx, open(missing, None));
        assert!(shell.open_paths().is_empty());
        handle_now(&mut shell, &ctx, open(fixture("text.pdf"), None));
        assert_eq!(shell.open_paths().len(), 1);
    }

    #[test]
    fn a_document_loads_off_the_root_pass_and_is_answered_once_tried() {
        let ctx = egui::Context::default();
        let _ = ctx.run_logic(&RawInput::default(), |_| {});
        let (mut shell, jobs, loads) = held_shell(&ctx);
        let path = fixture("text.pdf");
        let (answer, answers) = recorder();
        shell.open(&ctx, &path, None, Some(answer));
        // Nothing loaded in the root pass: the load waits for its worker.
        assert_eq!(loads.load(Ordering::SeqCst), 0);
        assert_eq!(jobs.lock().unwrap().len(), 1);
        shell.receive(&ctx);
        assert!(opening(&shell, &path), "no window while it loads");
        assert!(answers.lock().unwrap().is_empty(), "answered before tried");
        let _ = root_commands(&ctx);
        finish(&jobs, 0);
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        // The worker's result wakes the root, which puts up the window.
        assert!(ctx.has_requested_repaint_for(&ViewportId::ROOT));
        shell.receive(&ctx);
        assert_eq!(
            shell.open_paths(),
            vec![Windows::<Window>::canonical(&path)]
        );
        assert_eq!(*answers.lock().unwrap(), vec![Answer::Opened { pid: None }]);
        assert!(document(&shell, &path));
    }

    #[test]
    fn a_second_open_while_loading_waits_for_the_same_load() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, loads) = held_shell(&ctx);
        let path = fixture("text.pdf");
        let (first, first_answers) = recorder();
        let (second, second_answers) = recorder();
        shell.open(&ctx, &path, None, Some(first));
        // Another spelling of the same file, while the first still loads.
        let again = fixture("../fixtures/text.pdf");
        shell.open(&ctx, &again, Some(Target::Page(1)), Some(second));
        assert_eq!(jobs.lock().unwrap().len(), 1, "loaded twice");
        assert!(second_answers.lock().unwrap().is_empty());
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        assert_eq!(shell.open_paths().len(), 1);
        assert_eq!(
            *first_answers.lock().unwrap(),
            vec![Answer::Opened { pid: None }]
        );
        assert_eq!(
            *second_answers.lock().unwrap(),
            vec![Answer::Forward { pid: None }]
        );
        let (_, window) = shell.windows.iter().next().unwrap();
        assert_eq!(
            window.activation.take().unwrap().target,
            Some(Target::Page(1))
        );
    }

    #[test]
    fn a_failed_load_answers_everyone_waiting() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, _) = held_shell(&ctx);
        let missing = fixture("missing.pdf");
        let (first, first_answers) = recorder();
        let (second, second_answers) = recorder();
        shell.open(&ctx, &missing, None, Some(first));
        shell.open(&ctx, &missing, None, Some(second));
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert!(shell.open_paths().is_empty());
        for answers in [first_answers, second_answers] {
            assert!(
                matches!(&answers.lock().unwrap()[..], [Answer::Failed(e)] if e.contains("missing.pdf"))
            );
        }
        // Tried and failed: a later open loads it again.
        shell.open(&ctx, &missing, None, None);
        assert_eq!(jobs.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_load_that_panics_answers_failed() {
        let ctx = egui::Context::default();
        let open_doc: OpenDoc = Arc::new(|_, _, _, _| panic!("a broken file"));
        let mut shell =
            Shell::new(&ctx, open_doc, mpsc::channel()).with_spawn(Box::new(|job| job()));
        let path = fixture("text.pdf");
        let (answer, answers) = recorder();
        shell.open(&ctx, &path, None, Some(answer));
        shell.receive(&ctx);
        assert!(
            matches!(&answers.lock().unwrap()[..], [Answer::Failed(e)] if e.contains("text.pdf"))
        );
        assert!(shell.loading.is_empty());
    }

    /// The window of `path`, if there is one.
    fn window_of<'a>(shell: &'a Shell, path: &Path) -> Option<&'a Window> {
        let id = id_of(path);
        shell.windows.iter().find(|(i, _)| *i == id).map(|(_, w)| w)
    }

    /// Whether `path` has a window, and it is waiting for its document.
    fn opening(shell: &Shell, path: &Path) -> bool {
        window_of(shell, path).is_some_and(|w| lock(&w.pane).is_opening())
    }

    /// Whether `path` has a window that says it can't be opened.
    fn failed(shell: &Shell, path: &Path) -> bool {
        window_of(shell, path).is_some_and(|w| lock(&w.pane).is_failed())
    }

    /// Whether `path` has a window with its document in it.
    fn document(shell: &Shell, path: &Path) -> bool {
        window_of(shell, path).is_some_and(|w| lock(&w.pane).app().is_some())
    }

    /// Whether the shell brought the window of `path` forward since the
    /// last time this was asked.
    fn brought_forward(shell: &Shell, ctx: &egui::Context, path: &Path) -> bool {
        commands_to(&shown(shell, ctx), id_of(path)).contains(&ViewportCommand::Focus)
    }

    /// A file `name` in a folder of its own, which isn't there yet.
    fn absent(name: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::TempDir::new().unwrap();
        let path = std::fs::canonicalize(dir.path()).unwrap().join(name);
        (dir, path)
    }

    #[test]
    fn a_window_is_up_before_the_load_runs() {
        let ctx = egui::Context::default();
        let (mut shell, _jobs, loads) = held_shell(&ctx);
        let path = fixture("text.pdf");
        shell.open(&ctx, &path, None, None);
        assert!(opening(&shell, &path));
        assert_eq!(loads.load(Ordering::SeqCst), 0);
        let window = window_of(&shell, &path).unwrap();
        assert_eq!(window.title, "text.pdf — noido");
        assert!(window.active);
        assert!(root_commands(&ctx).contains(&ViewportCommand::RequestPaintWhileHidden));
    }

    /// A launch brings the app forward then, and not once the document is
    /// open: the reader may be elsewhere by that time.
    #[test]
    fn a_launch_is_told_once_the_window_is_up() {
        const OPENING: Answer = Answer::Opening { pid: None };
        const FORWARD: Answer = Answer::Forward { pid: None };
        let ctx = egui::Context::default();
        let (mut shell, jobs, _) = held_shell(&ctx);
        let (_dir, path) = absent("late.pdf");
        let (first, told_first) = full_recorder();
        shell.open(&ctx, &path, None, Some(first));
        assert_eq!(*told_first.lock().unwrap(), [OPENING]);
        let (second, told_second) = full_recorder();
        shell.open(&ctx, &path, None, Some(second));
        assert_eq!(*told_second.lock().unwrap(), [OPENING]);
        finish(&jobs, 0);
        shell.receive(&ctx);
        // The failed window waits for the document again.
        std::fs::write(&path, b"here now").unwrap();
        let (third, told_third) = full_recorder();
        shell.open(&ctx, &path, None, Some(third));
        assert_eq!(*told_third.lock().unwrap(), [OPENING]);
        finish(&jobs, 0);
        shell.receive(&ctx);
        // Open already: nothing to wait for.
        let (fourth, told_fourth) = full_recorder();
        shell.open(&ctx, &path, None, Some(fourth));
        assert_eq!(*told_fourth.lock().unwrap(), [FORWARD]);
    }

    #[test]
    fn the_document_takes_over_the_same_window() {
        let ctx = egui::Context::default();
        let _ = ctx.run_logic(&RawInput::default(), |_| {});
        let (mut shell, jobs, _) = held_shell(&ctx);
        let path = fixture("text.pdf");
        shell.open(&ctx, &path, None, None);
        let before = window_of(&shell, &path).map(|w| w.pane.clone()).unwrap();
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert_eq!(shell.windows.iter().count(), 1);
        assert!(document(&shell, &path));
        assert!(Arc::ptr_eq(
            &before,
            &window_of(&shell, &path).unwrap().pane
        ));
        assert!(ctx.has_requested_repaint_for(&id_of(&path)));
        assert!(
            !brought_forward(&shell, &ctx, &path),
            "took the focus from whatever the reader went on to"
        );
    }

    #[test]
    fn an_opening_window_has_the_frame_saved_for_the_path() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let path = fixture("text.pdf");
        let saved = DocState {
            frame: Some(some_frame()),
            ..crate::app::tests::remembered(0)
        };
        store
            .save(&store.load(DocKey::new(b"x", &path)).0, &saved)
            .unwrap();
        let ctx = egui::Context::default();
        let (shell, jobs, _) = held_shell(&ctx);
        let mut shell = shell.with_open_list(store);
        shell.open(&ctx, &path, None, None);
        assert_eq!(
            window_of(&shell, &path).unwrap().opens_at,
            Some(some_frame())
        );
        finish(&jobs, 0);
        shell.receive(&ctx);
        // The builder's place unchanged: egui would move the window.
        assert_eq!(
            window_of(&shell, &path).unwrap().opens_at,
            Some(some_frame())
        );
    }

    #[test]
    fn a_failed_load_stays_up_and_opens_again_in_the_same_window() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, loads) = held_shell(&ctx);
        let (_dir, path) = absent("late.pdf");
        shell.open(&ctx, &path, None, None);
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert!(failed(&shell, &path));
        assert!(!brought_forward(&shell, &ctx, &path));
        std::fs::write(&path, b"here now").unwrap();
        let (answer, answers) = recorder();
        shell.open(&ctx, &path, Some(Target::Page(2)), Some(answer));
        assert!(opening(&shell, &path));
        assert!(brought_forward(&shell, &ctx, &path));
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert_eq!(loads.load(Ordering::SeqCst), 2);
        assert_eq!(shell.windows.iter().count(), 1);
        assert!(document(&shell, &path));
        assert_eq!(*answers.lock().unwrap(), vec![Answer::Opened { pid: None }]);
    }

    #[test]
    fn closing_an_opening_window_gives_the_open_up() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, _) = held_shell(&ctx);
        let path = fixture("text.pdf");
        let (first, first_answers) = recorder();
        let (second, second_answers) = recorder();
        shell.open(&ctx, &path, None, Some(first));
        shell.open(&ctx, &path, None, Some(second));
        shell.handle(&ctx, Request::Closed(id_of(&path)));
        for answers in [first_answers, second_answers] {
            assert!(matches!(&answers.lock().unwrap()[..], [Answer::Failed(e)]
                    if e.contains("text.pdf") && e.contains("closed before it was open")));
        }
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert!(shell.windows.is_empty(), "came back after it was closed");
    }

    #[test]
    fn a_late_result_does_not_fill_a_window_opened_again() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, _) = held_shell(&ctx);
        let path = fixture("text.pdf");
        shell.open(&ctx, &path, Some(Target::Page(1)), None);
        shell.handle(&ctx, Request::Closed(id_of(&path)));
        shell.open(&ctx, &path, Some(Target::Page(2)), None);
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert!(opening(&shell, &path), "filled by the load given up");
        finish(&jobs, 0);
        shell.receive(&ctx);
        let window = window_of(&shell, &path).unwrap();
        assert_eq!(
            crate::app::tests::arrival_of(lock(&window.pane).app().unwrap()),
            Some(&Target::Page(2))
        );
    }

    #[test]
    fn a_second_open_brings_the_opening_window_forward_at_once() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, _) = held_shell(&ctx);
        let path = fixture("text.pdf");
        shell.open(&ctx, &path, None, None);
        assert!(!brought_forward(&shell, &ctx, &path));
        shell.open(&ctx, &path, Some(Target::Page(1)), None);
        assert!(brought_forward(&shell, &ctx, &path));
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert!(!brought_forward(&shell, &ctx, &path), "a second time");
    }

    #[test]
    fn a_restored_document_asked_for_gets_its_window_at_once() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let ctx = egui::Context::default();
        let (shell, jobs, _) = held_shell(&ctx);
        let mut shell = shell.with_open_list(store.clone());
        let (_dir, missing) = absent("gone.pdf");
        let path = fixture("text.pdf");
        shell.open_all_quietly(&[path.clone(), missing.clone()]);
        assert!(shell.windows.is_empty());
        shell.open(&ctx, &path, Some(Target::Page(1)), None);
        shell.open(&ctx, &missing, None, None);
        assert_eq!(jobs.lock().unwrap().len(), 2, "loaded twice");
        assert!(opening(&shell, &path) && opening(&shell, &missing));
        assert!(window_of(&shell, &path).unwrap().active);
        finish(&jobs, 0);
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert!(document(&shell, &path));
        assert!(failed(&shell, &missing), "skipped quietly");
        assert_eq!(
            window_of(&shell, &path)
                .unwrap()
                .activation
                .take()
                .unwrap()
                .target,
            Some(Target::Page(1))
        );
        assert_eq!(
            store.load_recent(),
            vec![Windows::<Window>::canonical(&path)]
        );
    }

    #[test]
    fn a_quit_keeps_an_opening_window_once_and_a_failed_one_not() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, _) = held_shell(&ctx);
        let (_dir, missing) = absent("gone.pdf");
        let path = fixture("text.pdf");
        shell.open(&ctx, &missing, None, None);
        finish(&jobs, 0);
        shell.receive(&ctx);
        shell.open(&ctx, &path, None, None);
        shell.handle(&ctx, Request::Quit);
        assert_eq!(
            shell.open_at_quit,
            Some(vec![Windows::<Window>::canonical(&path)])
        );
    }

    #[test]
    fn the_menu_passes_an_opening_window_by() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let ctx = egui::Context::default();
        let (shell, jobs, _) = held_shell(&ctx);
        let mut shell = shell.with_open_list(store);
        let path = fixture("text.pdf");
        shell.open(&ctx, &path, None, None);
        focus(&ctx, Some(id_of(&path)));
        shell.menu(&ctx, MenuCommand::Settings);
        finish(&jobs, 0);
        shell.receive(&ctx);
        let window = window_of(&shell, &path).unwrap();
        let mut pane = lock(&window.pane);
        let app = pane.app().unwrap();
        assert!(app.queued().is_empty());
        assert_eq!(crate::app::tests::recent_of(app).len(), 1);
    }

    #[test]
    fn restored_documents_all_appear_in_the_order_they_finish_loading() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, _) = held_shell(&ctx);
        let (a, b) = (fixture("text.pdf"), fixture("two-pages.pdf"));
        shell.open_all_quietly(&[a.clone(), b.clone()]);
        assert!(shell.open_paths().is_empty());
        finish(&jobs, 1);
        shell.receive(&ctx);
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert_eq!(
            shell.open_paths(),
            vec![
                Windows::<Window>::canonical(&b),
                Windows::<Window>::canonical(&a)
            ]
        );
    }

    /// Runs a root pass showing the windows: each window's builder and
    /// callback, by id.
    fn shown(
        shell: &Shell,
        ctx: &egui::Context,
    ) -> egui::OrderedViewportIdMap<egui::ViewportOutput> {
        ctx.set_embed_viewports(false);
        let output = ctx.run_ui(RawInput::default(), |ui| shell.show_windows(ui.ctx()));
        let viewports = output.viewport_output.clone();
        output.drop_without_applying_deltas();
        viewports
    }

    /// Runs the first frame of the window `id`, as eframe would once the
    /// window exists: the commands it sends, by viewport.
    fn first_frame(
        shell: &Shell,
        ctx: &egui::Context,
        id: ViewportId,
    ) -> egui::OrderedViewportIdMap<egui::ViewportOutput> {
        let callback = shown(shell, ctx)[&id].viewport_ui_cb.clone().unwrap();
        // A window's frame paints with noido's theme.
        crate::configure(ctx);
        // The windows eframe has, as each pass is told.
        let viewports = shell
            .windows
            .iter()
            .map(|(id, _)| (id, egui::ViewportInfo::default()))
            .collect();
        let output = ctx.run_ui(
            RawInput {
                viewport_id: id,
                viewports,
                ..Default::default()
            },
            |ui| callback(ui),
        );
        let viewports = output.viewport_output.clone();
        output.drop_without_applying_deltas();
        viewports
    }

    fn commands_to(
        viewports: &egui::OrderedViewportIdMap<egui::ViewportOutput>,
        id: ViewportId,
    ) -> Vec<ViewportCommand> {
        viewports
            .get(&id)
            .map(|v| v.commands.clone())
            .unwrap_or_default()
    }

    #[test]
    fn a_restored_document_after_the_named_one_leaves_it_in_front() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, _) = held_shell(&ctx);
        let (named, restored) = (fixture("text.pdf"), fixture("two-pages.pdf"));
        shell.open(&ctx, &named, None, None);
        finish(&jobs, 0);
        shell.open_all_quietly(std::slice::from_ref(&restored));
        finish(&jobs, 0);
        shell.receive(&ctx);
        let viewports = shown(&shell, &ctx);
        assert_eq!(viewports[&id_of(&restored)].builder.active, Some(false));
        assert_ne!(viewports[&id_of(&named)].builder.active, Some(false));
        // Once the restored window is up, the named one comes back on top;
        // on later frames it is left alone.
        let first = first_frame(&shell, &ctx, id_of(&restored));
        assert!(commands_to(&first, id_of(&named)).contains(&ViewportCommand::Focus));
        let second = first_frame(&shell, &ctx, id_of(&restored));
        assert!(!commands_to(&second, id_of(&named)).contains(&ViewportCommand::Focus));
    }

    #[test]
    fn focus_is_not_handed_to_a_window_closed_meanwhile() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, _) = held_shell(&ctx);
        let (named, restored) = (fixture("text.pdf"), fixture("two-pages.pdf"));
        shell.open(&ctx, &named, None, None);
        finish(&jobs, 0);
        shell.open_all_quietly(std::slice::from_ref(&restored));
        finish(&jobs, 0);
        shell.receive(&ctx);
        shell.handle(&ctx, Request::Closed(id_of(&named)));
        // A command to a viewport eframe no longer has would bring it back.
        let first = first_frame(&shell, &ctx, id_of(&restored));
        assert!(!first.contains_key(&id_of(&named)));
    }

    #[test]
    fn a_restored_document_before_the_requested_one_stays_behind_it() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, _) = held_shell(&ctx);
        let (restored, requested) = (fixture("two-pages.pdf"), fixture("text.pdf"));
        shell.open_all_quietly(std::slice::from_ref(&restored));
        // A Finder open, loading alongside.
        shell.open(&ctx, &requested, None, None);
        finish(&jobs, 0);
        shell.receive(&ctx);
        let viewports = shown(&shell, &ctx);
        assert_eq!(viewports[&id_of(&restored)].builder.active, Some(false));
        assert_ne!(viewports[&id_of(&requested)].builder.active, Some(false));
        // Still opening, the requested one has a window to give the focus
        // back to.
        let first = first_frame(&shell, &ctx, id_of(&restored));
        assert!(commands_to(&first, id_of(&requested)).contains(&ViewportCommand::Focus));
    }

    #[test]
    fn restored_documents_alone_open_as_usual() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, _) = held_shell(&ctx);
        let path = fixture("text.pdf");
        shell.open_all_quietly(std::slice::from_ref(&path));
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert_ne!(
            shown(&shell, &ctx)[&id_of(&path)].builder.active,
            Some(false)
        );
    }

    #[test]
    fn a_finder_open_still_loading_means_no_open_panel() {
        let ctx = egui::Context::default();
        let probe = IncomingProbe::default();
        let (shell, _jobs, _) = held_shell(&ctx);
        let mut shell = shell
            .with_open_panel_at_start()
            .with_incoming(probe.incoming());
        let now = Instant::now();
        shell.settle_start(now);
        probe.queue.lock().unwrap().push(fixture("text.pdf").into());
        shell.receive(&ctx);
        shell.settle_start(now + START_QUIET);
        assert!(shell.received.try_recv().is_err());
        assert!(opening(&shell, &fixture("text.pdf")));
    }

    #[test]
    fn restored_documents_still_loading_mean_no_open_panel() {
        let ctx = egui::Context::default();
        let (shell, jobs, _) = held_shell(&ctx);
        let mut shell = shell.with_open_panel_at_start();
        shell.open_all_quietly(&[fixture("text.pdf"), fixture("gone.pdf")]);
        let now = Instant::now();
        shell.settle_start(now);
        shell.settle_start(now + START_QUIET);
        assert!(shell.received.try_recv().is_err());
        // One fails; the other still counts.
        finish(&jobs, 1);
        shell.receive(&ctx);
        shell.settle_start(now + START_QUIET * 2);
        assert!(shell.received.try_recv().is_err());
    }

    #[test]
    fn restored_documents_that_all_fail_bring_back_the_open_panel() {
        let ctx = egui::Context::default();
        let (shell, jobs, _) = held_shell(&ctx);
        let mut shell = shell.with_open_panel_at_start();
        shell.open_all_quietly(&[fixture("gone.pdf"), fixture("lost.pdf")]);
        let now = Instant::now();
        shell.settle_start(now);
        shell.settle_start(now + START_QUIET);
        assert!(shell.received.try_recv().is_err(), "while loading");
        finish(&jobs, 0);
        shell.receive(&ctx);
        shell.settle_start(now + START_QUIET);
        assert!(shell.received.try_recv().is_err(), "one still loading");
        finish(&jobs, 0);
        shell.receive(&ctx);
        shell.settle_start(now + START_QUIET);
        assert!(matches!(shell.received.try_recv(), Ok(Request::OpenPanel)));
    }

    #[test]
    fn quitting_while_a_document_loads_keeps_it_in_the_open_list() {
        let ctx = egui::Context::default();
        let (mut shell, _jobs, _) = held_shell(&ctx);
        let path = fixture("text.pdf");
        shell.open(&ctx, &path, None, None);
        shell.handle(&ctx, Request::Quit);
        assert_eq!(
            shell.open_at_quit,
            Some(vec![Windows::<Window>::canonical(&path)])
        );
    }

    #[test]
    fn quitting_answers_a_launch_whose_document_is_loading() {
        let ctx = egui::Context::default();
        let (mut shell, _jobs, _) = held_shell(&ctx);
        let path = fixture("text.pdf");
        let (first, first_answers) = recorder();
        let (second, second_answers) = recorder();
        shell.open(&ctx, &path, None, Some(first));
        shell.open(&ctx, &path, None, Some(second));
        shell.handle(&ctx, Request::Quit);
        // Some quits come here twice.
        shell.shut_down();
        assert_eq!(*first_answers.lock().unwrap(), vec![Answer::Quitting]);
        assert_eq!(*second_answers.lock().unwrap(), vec![Answer::Quitting]);
        assert_eq!(
            shell.open_at_quit,
            Some(vec![Windows::<Window>::canonical(&path)])
        );
    }

    /// A launch that has handed `path` over, not yet taken in: where it
    /// waits for the shell, and what it is told.
    #[cfg(unix)]
    fn waiting_launch(
        path: PathBuf,
    ) -> (
        AppRequests,
        std::thread::JoinHandle<crate::instance::AppClaim>,
    ) {
        use crate::instance::{AppClaim, OpenRequest, claim_app_at};

        const LONG: Duration = Duration::from_secs(30);
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let AppClaim::First(listener) = claim_app_at(&address, LONG, LONG, None, &|_| {}) else {
            panic!("first claim");
        };
        let (tx, arrived) = mpsc::channel();
        let requests = listener.serve(Arc::new(move || {
            let _ = tx.send(());
        }));
        let launch = std::thread::spawn(move || {
            let request = OpenRequest { path, target: None };
            claim_app_at(&address, LONG, LONG, Some(&request), &|_| {})
        });
        arrived.recv_timeout(LONG).unwrap();
        (requests, launch)
    }

    #[cfg(unix)]
    #[test]
    fn quitting_answers_a_launch_not_yet_taken_in() {
        let ctx = egui::Context::default();
        let (requests, launch) = waiting_launch(fixture("text.pdf"));
        let mut shell = shell_with(&ctx, None).with_app_requests(requests);
        shell.handle(&ctx, Request::Quit);
        let told = launch.join().unwrap();
        assert!(matches!(told, crate::instance::AppClaim::Quitting));
    }

    #[cfg(unix)]
    #[test]
    fn a_launch_is_not_sent_to_a_window_about_to_quit() {
        use crate::instance::AppClaim;

        let ctx = egui::Context::default();
        let path = fixture("text.pdf");
        let (requests, launch) = waiting_launch(path.clone());
        let mut shell = shell_with(&ctx, None).with_app_requests(requests);
        shell.open(&ctx, &path, None, None);
        // Asked for, and carried out in the pass that takes the launch in.
        shell.requests().send(Request::Quit);
        shell.receive(&ctx);
        match launch.join().unwrap() {
            AppClaim::Quitting => {}
            AppClaim::Running(answer) => panic!("told {answer:?}"),
            AppClaim::First(_) | AppClaim::Unavailable => panic!("not handed over"),
        }
    }

    #[test]
    fn closing_the_last_window_keeps_the_shell() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None);
        let path = fixture("text.pdf");
        handle_now(&mut shell, &ctx, open(path.clone(), None));
        let id = Windows::<Window>::id_for(&Windows::<Window>::canonical(&path));
        shell.handle(&ctx, Request::Closed(id));
        assert!(shell.open_paths().is_empty());
        assert!(!root_commands(&ctx).contains(&ViewportCommand::Close));
        // A second close of the same window is nothing.
        shell.handle(&ctx, Request::Closed(id));
        handle_now(&mut shell, &ctx, open(fixture("two-pages.pdf"), None));
        assert_eq!(shell.open_paths().len(), 1);
    }

    #[test]
    fn closing_a_window_saves_it() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let store = Store::at(dir.path());
        let mut shell = shell_with(&ctx, Some(store.clone()));
        let path = fixture("text.pdf");
        handle_now(&mut shell, &ctx, open(path.clone(), None));
        let id = Windows::<Window>::id_for(&Windows::<Window>::canonical(&path));
        shell.handle(&ctx, Request::Closed(id));
        assert!(store.load(DocKey::new(b"x", &path)).1.is_some());
    }

    #[test]
    fn quit_after_the_last_window_records_nothing() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None);
        let path = fixture("text.pdf");
        handle_now(&mut shell, &ctx, open(path.clone(), None));
        let id = Windows::<Window>::id_for(&Windows::<Window>::canonical(&path));
        shell.handle(&ctx, Request::Closed(id));
        shell.handle(&ctx, Request::Quit);
        assert_eq!(shell.open_at_quit, Some(vec![]));
    }

    #[test]
    fn quit_saves_every_window_and_closes_the_root() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, Some(Store::at(dir.path())));
        let (a, b) = (fixture("text.pdf"), fixture("two-pages.pdf"));
        handle_now(&mut shell, &ctx, open(a.clone(), None));
        handle_now(&mut shell, &ctx, open(b.clone(), None));
        shell.handle(&ctx, Request::Quit);
        let store = Store::at(dir.path());
        for path in [&a, &b] {
            assert!(store.load(DocKey::new(b"x", path)).1.is_some(), "{path:?}");
        }
        assert_eq!(shell.open_at_quit, Some(shell.open_paths()));
        assert_eq!(shell.open_paths().len(), 2);
        assert!(root_commands(&ctx).contains(&ViewportCommand::Close));
    }

    /// With no window left, too: one that has just closed may have changed
    /// something.
    #[test]
    fn a_quit_waits_for_settings_and_presets_and_does_not_ask() {
        let ctx = egui::Context::default();
        let (feeds, failing) = crate::feed::tests::Failing::feeds();
        let mut shell = shell_with(&ctx, None).with_feeds(feeds);
        assert!(shell.saver()(), "macOS may not quit");
        let all = ["flush", "retry", "unsaved", "give up"];
        assert_eq!(failing.asked(), all);
        shell.left_unsaved.store(false, Ordering::SeqCst);
        shell.handle(&ctx, Request::Quit);
        assert!(quits(&ctx));
        // Once: a disk that hangs isn't waited for again.
        assert_eq!(failing.asked(), all);
        assert!(shell.left_unsaved.load(Ordering::SeqCst), "said nothing");
    }

    /// A shell with `paths` open, a page pinned in each, whose saves all
    /// fail: a file is where the store's `docs` directory belongs, the path
    /// given.
    fn unsaveable(
        ctx: &egui::Context,
        dir: &tempfile::TempDir,
        paths: &[&PathBuf],
    ) -> (Shell, PathBuf) {
        let blocked = dir.path().join("docs");
        std::fs::write(&blocked, "not a directory").unwrap();
        let store = Store::at(dir.path());
        let mut shell = shell_with(ctx, Some(store.clone()));
        shell.open_list = Some(store);
        for path in paths {
            handle_now(&mut shell, ctx, open((*path).clone(), None));
        }
        shell.each_app(pin_first_page);
        (shell, blocked)
    }

    /// Takes the pin off the document at `at`: only its place isn't saved.
    fn unpin(shell: &Shell, ctx: &egui::Context, at: usize) {
        shell.show_in(ctx, id_at(shell, at), |pane, _| {
            crate::app::tests::unpin_first_page(pane.app().unwrap());
        });
    }

    #[test]
    fn a_quit_that_loses_only_the_place_does_not_ask() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let (a, b) = (fixture("text.pdf"), fixture("two-pages.pdf"));
        let (mut shell, _) = unsaveable(&ctx, &dir, &[&a, &b]);
        unpin(&shell, &ctx, 0);
        // Of the two, one has something to lose.
        shell.handle(&ctx, Request::Quit);
        assert!(!quits(&ctx));
        let asking = asking(&shell, &ctx);
        assert_eq!(asking.len(), 1, "{asking:?}");
        assert_eq!(asking[0].0, id_at(&shell, 1));
        let texts = &asking[0].1;
        assert!(texts.iter().any(|t| t.contains("“two-pages.pdf”")));
        assert!(!texts.iter().any(|t| t.contains("“text.pdf”")), "{texts:?}");
        unpin(&shell, &ctx, 1);
        shell.handle(&ctx, Request::Quit);
        assert!(quits(&ctx), "asked about a reading place");
        assert!(shell.left_unsaved.load(Ordering::SeqCst), "said nothing");
    }

    #[test]
    fn a_window_that_loses_only_the_place_closes() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let a = fixture("text.pdf");
        let (mut shell, _) = unsaveable(&ctx, &dir, &[&a]);
        unpin(&shell, &ctx, 0);
        shell.handle(&ctx, Request::Closed(id_at(&shell, 0)));
        assert!(shell.open_paths().is_empty());
    }

    /// The app may be hidden, or another one in front, when it is told to
    /// quit from the Dock: a window that asks unseen looks like a quit that
    /// does nothing.
    #[test]
    fn a_question_shows_the_app_and_calls_for_attention() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let a = fixture("text.pdf");
        let (shell, _) = unsaveable(&ctx, &dir, &[&a]);
        let id = id_at(&shell, 0);
        let marks = ctx.clone();
        let mark = ViewportCommand::Title("unhidden".to_owned());
        let unhidden = mark.clone();
        let mut shell = shell.with_unhide(Box::new(move || {
            marks.send_viewport_cmd_to(id, unhidden.clone());
        }));
        shell.handle(&ctx, Request::Quit);
        let commands = commands_to(&shown(&shell, &ctx), id);
        let at = |command: &ViewportCommand| commands.iter().position(|c| c == command);
        let focus = at(&ViewportCommand::Focus).expect("no focus");
        assert!(at(&mark).is_some_and(|at| at < focus), "{commands:?}");
        // Until the app is in front, not for a moment.
        let critical = ViewportCommand::RequestUserAttention(egui::UserAttentionType::Critical);
        assert!(at(&critical).is_some(), "{commands:?}");
    }

    /// The document's last save hangs, and is given up. The list of open
    /// documents comes after it, and can still be written once it is done.
    #[cfg(unix)]
    #[test]
    fn the_open_documents_are_waited_for_when_quitting_anyway() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let a = fixture("text.pdf");
        let (mut shell, blocked) = unsaveable(&ctx, &dir, &[&a]);
        let store = shell.open_list.clone().unwrap();
        shell.handle(&ctx, Request::Quit);
        std::fs::remove_file(&blocked).unwrap();
        let pipe = store.state_path(&store.load(DocKey::new(b"x", &a)).0);
        std::fs::create_dir_all(pipe.parent().unwrap()).unwrap();
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        shell.retry_wait = Duration::ZERO;
        let hanging = pipe.clone();
        let lets_go = std::thread::spawn(move || {
            // By now a quit that doesn't wait is long over.
            std::thread::sleep(Duration::from_millis(300));
            crate::app::tests::let_go(&hanging);
        });
        shell.handle(&ctx, Request::QuitAnyway);
        assert!(shell.left_unsaved.load(Ordering::SeqCst));
        // Read by a store of its own: this one knows what is still queued.
        let listed = Store::at(dir.path()).load_open();
        lets_go.join().unwrap();
        assert_eq!(listed, vec![a]);
    }

    /// The windows that show the question, and the texts in them.
    fn asking(shell: &Shell, ctx: &egui::Context) -> Vec<(ViewportId, Vec<String>)> {
        crate::configure(ctx);
        shell
            .windows
            .iter()
            .filter_map(|(id, _)| {
                // The first frame only measures the question.
                window_texts(shell, ctx, id);
                let texts = window_texts(shell, ctx, id);
                texts
                    .iter()
                    .any(|text| text == "Cancel")
                    .then_some((id, texts))
            })
            .collect()
    }

    /// The texts the window `id` paints.
    fn window_texts(shell: &Shell, ctx: &egui::Context, id: ViewportId) -> Vec<String> {
        fn collect(shape: &egui::Shape, into: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => into.push(t.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, into)),
                _ => {}
            }
        }
        let pane = shell.windows.iter().find(|(i, _)| *i == id).unwrap().1;
        let input = RawInput {
            viewport_id: id,
            viewports: std::iter::once((id, egui::ViewportInfo::default())).collect(),
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 700.0),
            )),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| lock(&pane.pane).show(ui, None));
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect(&clipped.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    }

    fn id_at(shell: &Shell, at: usize) -> ViewportId {
        shell.windows.iter().nth(at).unwrap().0
    }

    fn quits(ctx: &egui::Context) -> bool {
        root_commands(ctx).contains(&ViewportCommand::Close)
    }

    #[test]
    fn a_quit_that_cannot_save_asks_once_for_all_windows() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let (a, b) = (fixture("text.pdf"), fixture("two-pages.pdf"));
        let (mut shell, _) = unsaveable(&ctx, &dir, &[&a, &b]);
        shell.handle(&ctx, Request::Quit);
        assert!(!quits(&ctx), "quit with the changes lost");
        assert_eq!(shell.open_at_quit, None);
        let asking = asking(&shell, &ctx);
        assert_eq!(asking.len(), 1, "{asking:?}");
        let (id, texts) = &asking[0];
        assert_eq!(*id, id_at(&shell, 0));
        for wanted in ["Quit anyway?", "“text.pdf”: ", "“two-pages.pdf”: "] {
            assert!(
                texts.iter().any(|t| t.starts_with(wanted)),
                "{wanted}: {texts:?}"
            );
        }
        // Asked again, there is still one question.
        shell.handle(&ctx, Request::Quit);
        assert!(!quits(&ctx));
        assert_eq!(self::asking(&shell, &ctx).len(), 1);
    }

    /// Only one of two can't be saved: a folder is where its file belongs.
    #[test]
    fn a_quit_names_only_what_is_not_saved() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let store = Store::at(dir.path());
        let mut shell = shell_with(&ctx, Some(store.clone()));
        let (a, b) = (fixture("text.pdf"), fixture("two-pages.pdf"));
        for path in [&a, &b] {
            handle_now(&mut shell, &ctx, open(path.clone(), None));
        }
        // The fakes all have the same contents, and so one file: the
        // second document gets one of its own.
        let id = id_at(&shell, 1);
        let (slot, _) = store.load(DocKey::new(b"y", &b));
        let blocked = store.state_path(&slot);
        std::fs::create_dir_all(blocked.join("in the way")).unwrap();
        shell.show_in(&ctx, id, |pane, _| {
            pane.fill(
                blank_app()
                    .with_name("two-pages.pdf".to_owned())
                    .with_persistence(store.clone(), slot, None),
            );
            pin_first_page(pane.app().unwrap());
        });
        shell.handle(&ctx, Request::Quit);
        let asking = asking(&shell, &ctx);
        assert_eq!(asking.len(), 1, "{asking:?}");
        assert_eq!(asking[0].0, id);
        let texts = &asking[0].1;
        assert!(
            texts
                .iter()
                .any(|t| t.starts_with("The latest changes to “two-pages.pdf” ")),
            "{texts:?}"
        );
        assert!(!texts.iter().any(|t| t.contains("“text.pdf”")), "{texts:?}");
    }

    #[test]
    fn the_window_in_use_asks_and_comes_forward() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let (a, b) = (fixture("text.pdf"), fixture("two-pages.pdf"));
        let (mut shell, _) = unsaveable(&ctx, &dir, &[&a, &b]);
        let id = id_at(&shell, 1);
        focus(&ctx, Some(id));
        shell.handle(&ctx, Request::Quit);
        let commands = commands_to(&shown(&shell, &ctx), id);
        assert!(commands.contains(&ViewportCommand::Minimized(false)));
        assert!(commands.contains(&ViewportCommand::Focus), "{commands:?}");
        let asking = asking(&shell, &ctx);
        assert_eq!(asking.len(), 1, "{asking:?}");
        assert_eq!(asking[0].0, id);
    }

    #[test]
    fn a_quit_anyway_quits_and_says_it_once() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let a = fixture("text.pdf");
        let (mut shell, _) = unsaveable(&ctx, &dir, &[&a]);
        shell.handle(&ctx, Request::Quit);
        shell.handle(&ctx, Request::QuitAnyway);
        assert!(quits(&ctx));
        assert_eq!(shell.open_at_quit, Some(shell.open_paths()));
        assert!(shell.left_unsaved.load(Ordering::SeqCst));
        eframe::App::on_exit(&mut shell);
    }

    /// The disk has room again, and the reader quits once more.
    #[test]
    fn after_cancel_the_next_quit_saves_and_quits() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let a = fixture("text.pdf");
        let (mut shell, blocked) = unsaveable(&ctx, &dir, &[&a]);
        shell.handle(&ctx, Request::Quit);
        assert_eq!(asking(&shell, &ctx).len(), 1);
        std::fs::remove_file(&blocked).unwrap();
        shell.handle(&ctx, Request::Quit);
        assert!(quits(&ctx));
        let store = Store::at(dir.path());
        assert!(store.load(DocKey::new(b"x", &a)).1.is_some());
    }

    /// ⌘Q, the Dock: AppKit asks first, between the shell's frames.
    #[test]
    fn a_quit_from_macos_saves_or_is_asked_about() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let (a, b) = (fixture("text.pdf"), fixture("two-pages.pdf"));
        let (mut shell, blocked) = unsaveable(&ctx, &dir, &[&a]);
        let save = shell.saver();
        handle_now(&mut shell, &ctx, open(b, None));
        assert!(!save(), "said to be saved");
        shell.menu(&ctx, MenuCommand::Quit);
        assert!(!quits(&ctx));
        assert_eq!(asking(&shell, &ctx).len(), 1);
        // There is room again at the next one.
        std::fs::remove_file(&blocked).unwrap();
        assert!(save());
        let store = Store::at(dir.path());
        assert!(store.load(DocKey::new(b"x", &a)).1.is_some());
        shell.menu(&ctx, MenuCommand::Quit);
        assert!(quits(&ctx));
    }

    #[test]
    fn a_quit_from_macos_during_a_frame_is_left_to_the_shell() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None);
        let save = shell.saver();
        assert!(save(), "nothing is open");
        handle_now(&mut shell, &ctx, open(fixture("text.pdf"), None));
        let pane = shell.windows.iter().next().unwrap().1.pane.clone();
        let frame = lock(&pane);
        assert!(!save());
        drop(frame);
        assert!(save());
    }

    /// The saver saved nothing then: the shell tries as often as for a quit
    /// of noido's own.
    #[test]
    fn a_quit_from_macos_during_a_frame_is_tried_twice() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let a = fixture("text.pdf");
        let (mut shell, blocked) = unsaveable(&ctx, &dir, &[&a]);
        let pane = shell.windows.iter().next().unwrap().1.pane.clone();
        // What is in the way of the first try is gone at the second.
        crate::app::tests::on_failed_save(
            lock(&pane).app().unwrap(),
            Arc::new(move || {
                let _ = std::fs::remove_file(&blocked);
            }),
        );
        let save = shell.saver();
        let frame = lock(&pane);
        assert!(!save());
        drop(frame);
        shell.menu(&ctx, MenuCommand::Quit);
        assert!(quits(&ctx), "asked after one try");
    }

    #[test]
    fn a_quit_from_macos_that_loses_only_the_place_goes_ahead() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let a = fixture("text.pdf");
        let (mut shell, _) = unsaveable(&ctx, &dir, &[&a]);
        let save = shell.saver();
        assert!(!save(), "a pin is lost");
        assert!(!shell.left_unsaved.load(Ordering::SeqCst));
        unpin(&shell, &ctx, 0);
        assert!(save(), "held back for a reading place");
        // Said by the saver, and given up: the exit waits for no more.
        assert!(shell.left_unsaved.load(Ordering::SeqCst));
        eframe::App::on_exit(&mut shell);
        assert_eq!(Store::at(dir.path()).load_open(), vec![a]);
    }

    #[test]
    fn closing_a_window_that_cannot_be_saved_asks_and_keeps_it() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let (a, b) = (fixture("text.pdf"), fixture("two-pages.pdf"));
        let (mut shell, _) = unsaveable(&ctx, &dir, &[&a, &b]);
        // A question about quitting gives way to the newer one.
        shell.handle(&ctx, Request::Quit);
        let id = id_at(&shell, 1);
        shell.handle(&ctx, Request::Closed(id));
        assert_eq!(shell.open_paths().len(), 2);
        let asking = asking(&shell, &ctx);
        assert_eq!(asking.len(), 1, "{asking:?}");
        assert_eq!(asking[0].0, id);
        assert!(asking[0].1.iter().any(|t| t == "Close anyway?"));
        shell.handle(&ctx, Request::CloseAnyway(id));
        assert_eq!(shell.open_paths(), vec![a]);
        assert!(!quits(&ctx));
    }

    #[test]
    fn the_questions_button_reaches_the_shell() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let a = fixture("text.pdf");
        let (mut shell, _) = unsaveable(&ctx, &dir, &[&a]);
        shell.handle(&ctx, Request::Quit);
        let id = id_at(&shell, 0);
        shell.show_in(&ctx, id, |pane, _| {
            crate::app::tests::go_anyway(pane.app().unwrap());
        });
        shell.receive(&ctx);
        assert!(quits(&ctx));
    }

    /// Neither has anyone to ask: a signal may be the session's end, and at
    /// `on_exit` the windows are gone.
    #[test]
    fn a_signal_and_the_exit_do_not_ask() {
        let a = fixture("text.pdf");
        for signal in [true, false] {
            let dir = tempfile::TempDir::new().unwrap();
            let ctx = egui::Context::default();
            let (mut shell, _) = unsaveable(&ctx, &dir, &[&a]);
            if signal {
                shell.handle(&ctx, Request::QuitNow);
                assert!(quits(&ctx));
            } else {
                eframe::App::on_exit(&mut shell);
            }
            assert!(
                shell.left_unsaved.load(Ordering::SeqCst),
                "said nothing, signal {signal}"
            );
            assert!(asking(&shell, &ctx).is_empty(), "signal {signal}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn launches_are_taken_in_again_while_a_quit_is_asked_about() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let a = fixture("text.pdf");
        let (requests, launch) = waiting_launch(a.clone());
        let (shell, _) = unsaveable(&ctx, &dir, &[&a]);
        let mut shell = shell.with_app_requests(requests.clone());
        shell.requests().send(Request::Quit);
        assert!(requests.is_quitting());
        shell.receive(&ctx);
        assert!(!quits(&ctx));
        assert!(!requests.is_quitting(), "turned away by an app that stays");
        assert!(matches!(
            launch.join().unwrap(),
            crate::instance::AppClaim::Quitting
        ));
    }

    /// The first saves failed; the last try, for which a pipe is where the
    /// document's file belongs, never ends.
    #[cfg(unix)]
    #[test]
    fn a_save_that_hangs_does_not_hold_up_quitting_anyway() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let a = fixture("text.pdf");
        let (mut shell, blocked) = unsaveable(&ctx, &dir, &[&a]);
        shell.handle(&ctx, Request::Quit);
        std::fs::remove_file(&blocked).unwrap();
        let store = Store::at(dir.path());
        let pipe = store.state_path(&store.load(DocKey::new(b"x", &a)).0);
        std::fs::create_dir_all(pipe.parent().unwrap()).unwrap();
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        shell.retry_wait = Duration::ZERO;
        shell.list_wait = Duration::ZERO;
        shell.handle(&ctx, Request::QuitAnyway);
        assert!(quits(&ctx));
        assert!(shell.left_unsaved.load(Ordering::SeqCst));
        eframe::App::on_exit(&mut shell);
        drop(shell);
        crate::app::tests::let_go(&pipe);
    }

    /// A pipe is where the document's file belongs: the write waits for
    /// somebody at its other end.
    #[cfg(unix)]
    #[test]
    fn a_save_that_hangs_does_not_keep_a_window_open() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let a = fixture("text.pdf");
        let store = Store::at(dir.path());
        let mut shell = shell_with(&ctx, Some(store.clone()));
        handle_now(&mut shell, &ctx, open(a.clone(), None));
        let (slot, _) = store.load(DocKey::new(b"x", &a));
        let pipe = store.state_path(&slot);
        std::fs::create_dir_all(pipe.parent().unwrap()).unwrap();
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        shell.close_wait = Duration::ZERO;
        let id = id_at(&shell, 0);
        shell.handle(&ctx, Request::Closed(id));
        assert!(shell.open_paths().is_empty(), "waits for the disk");
        crate::app::tests::let_go(&pipe);
        store.flush();
    }

    /// Of a shell's windows, only the one in focus paints unasked.
    #[test]
    fn a_changed_setting_reaches_every_window_and_repaints_it() {
        let ctx = egui::Context::default();
        let _ = ctx.run_logic(&RawInput::default(), |_| {});
        let feed = SettingsFeed::load(None);
        let (settings, waking) = (feed.clone(), ctx.clone());
        let open_doc: OpenDoc = Arc::new(move |_, _, _, id| {
            let waker = crate::document::shared_waker(&waking, id);
            Ok(blank_app().with_settings(Choices::new(settings.clone(), waker)))
        });
        let mut shell =
            Shell::new(&ctx, open_doc, mpsc::channel()).with_spawn(Box::new(|job| job()));
        handle_now(&mut shell, &ctx, open(fixture("text.pdf"), None));
        handle_now(&mut shell, &ctx, open(fixture("two-pages.pdf"), None));
        let ids: Vec<_> = shell.windows.iter().map(|(id, _)| id).collect();
        assert_eq!(ids.len(), 2);
        // Let the repaints the opening asked for pass.
        for id in ids.iter().chain([&ViewportId::ROOT]).cycle().take(9) {
            let input = RawInput {
                viewport_id: *id,
                ..Default::default()
            };
            let _ = ctx.run_logic(&input, |_| {});
        }
        for id in &ids {
            assert!(!ctx.has_requested_repaint_for(id), "{id:?} before");
        }
        let from = Settings::default();
        let mut to = from;
        to.new_documents.gapless = !from.new_documents.gapless;
        feed.change(Change { from, to });
        for (id, window) in shell.windows.iter() {
            assert!(ctx.has_requested_repaint_for(&id), "{id:?} after");
            let mut pane = lock(&window.pane);
            pane.logic_pass(&ctx);
            assert_eq!(settings_of(pane.app().unwrap()), to);
        }
    }

    #[test]
    fn a_window_asks_through_the_shell_and_wakes_the_root() {
        let ctx = egui::Context::default();
        let _ = ctx.run_logic(&RawInput::default(), |_| {});
        let mut shell = shell_with(&ctx, None);
        shell.requests().send(open(fixture("text.pdf"), None));
        assert!(ctx.has_requested_repaint_for(&ViewportId::ROOT));
        shell.receive(&ctx);
        assert_eq!(shell.open_paths().len(), 1);
    }

    #[test]
    fn a_hidden_root_paints_when_a_window_opens() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None);
        handle_now(&mut shell, &ctx, open(fixture("text.pdf"), None));
        assert!(root_commands(&ctx).contains(&ViewportCommand::RequestPaintWhileHidden));
    }

    #[test]
    fn a_hidden_root_paints_when_a_window_closes() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None);
        let path = fixture("text.pdf");
        handle_now(&mut shell, &ctx, open(path.clone(), None));
        let _ = root_commands(&ctx);
        let id = Windows::<Window>::id_for(&Windows::<Window>::canonical(&path));
        shell.handle(&ctx, Request::Closed(id));
        assert!(root_commands(&ctx).contains(&ViewportCommand::RequestPaintWhileHidden));
    }

    #[test]
    fn a_hidden_root_paints_to_quit() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None);
        shell.handle(&ctx, Request::Quit);
        let commands = root_commands(&ctx);
        assert!(commands.contains(&ViewportCommand::RequestPaintWhileHidden));
        assert!(commands.contains(&ViewportCommand::Close));
    }

    /// What the incoming fixture shares with the shell.
    #[derive(Default)]
    struct IncomingProbe {
        queue: Arc<Mutex<Vec<std::ffi::OsString>>>,
    }

    impl IncomingProbe {
        fn incoming(&self) -> Incoming {
            let queue = self.queue.clone();
            Incoming {
                take: Box::new(move || std::mem::take(&mut *queue.lock().unwrap())),
            }
        }
    }

    #[test]
    fn incoming_documents_open_in_order() {
        let ctx = egui::Context::default();
        let probe = IncomingProbe::default();
        let mut shell = shell_with(&ctx, None).with_incoming(probe.incoming());
        shell.receive(&ctx);
        assert!(shell.open_paths().is_empty());
        let (a, b) = (fixture("two-pages.pdf"), fixture("text.pdf"));
        let url = format!("file://{}", a.display());
        probe
            .queue
            .lock()
            .unwrap()
            .extend([url.into(), b.clone().into()]);
        shell.receive(&ctx);
        shell.receive(&ctx);
        assert_eq!(
            shell.open_paths(),
            vec![
                Windows::<Window>::canonical(&a),
                Windows::<Window>::canonical(&b)
            ]
        );
    }

    /// Links that name no local file, as a browser hands them over.
    const BAD_LINK: &str = "noido://example.com/x.pdf";
    const OTHER_BAD_LINK: &str = "https://example.com/x.pdf";

    #[test]
    fn a_link_that_cannot_be_read_says_so_in_one_window() {
        let ctx = egui::Context::default();
        let probe = IncomingProbe::default();
        let mut shell = shell_with(&ctx, None).with_incoming(probe.incoming());
        let come = |shell: &mut Shell, links: &[&str]| {
            let links = links.iter().map(|link| link.into());
            probe.queue.lock().unwrap().extend(links);
            shell.receive(&ctx);
        };
        come(&mut shell, &[BAD_LINK, BAD_LINK]);
        let link = Path::new(BAD_LINK);
        assert!(failed(&shell, link), "no window says so");
        assert_eq!(shell.windows.iter().count(), 1);
        let said = lock(&window_of(&shell, link).unwrap().pane)
            .failure()
            .map(str::to_owned);
        assert_eq!(said, Some(format!("{BAD_LINK}: not a local file")));
        assert_eq!(window_of(&shell, link).unwrap().title, "noido");
        // Again later: the same window, in front.
        shown(&shell, &ctx);
        come(&mut shell, &[BAD_LINK]);
        assert_eq!(shell.windows.iter().count(), 1);
        assert!(brought_forward(&shell, &ctx, link));
        // Another link is another failure.
        come(&mut shell, &[OTHER_BAD_LINK]);
        assert!(failed(&shell, Path::new(OTHER_BAD_LINK)));
        assert_eq!(shell.windows.iter().count(), 2);
    }

    #[test]
    fn a_link_that_cannot_be_read_leaves_nothing_behind() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let ctx = egui::Context::default();
        let probe = IncomingProbe::default();
        let mut shell = shell_with(&ctx, None)
            .with_open_list(store.clone())
            .with_incoming(probe.incoming());
        probe.queue.lock().unwrap().push(BAD_LINK.into());
        shell.receive(&ctx);
        let id = id_of(Path::new(BAD_LINK));
        first_frame(&shell, &ctx, id);
        assert!(shell.open_paths().is_empty());
        handle_now(&mut shell, &ctx, Request::Closed(id));
        assert!(shell.windows.is_empty(), "not closed");
        probe.queue.lock().unwrap().push(BAD_LINK.into());
        shell.receive(&ctx);
        assert!(failed(&shell, Path::new(BAD_LINK)), "not said again");
        shell.shut_down();
        assert_eq!(store.load_open(), Vec::<PathBuf>::new());
        assert_eq!(store.recent(), Vec::<PathBuf>::new());
        assert_eq!(store.frame_for(Path::new(BAD_LINK)), None);
    }

    #[test]
    fn a_link_that_cannot_be_read_at_the_start_keeps_the_open_panel_away() {
        let ctx = egui::Context::default();
        let probe = IncomingProbe::default();
        let mut shell = shell_with(&ctx, None)
            .with_open_panel_at_start()
            .with_incoming(probe.incoming());
        let restored = fixture("text.pdf");
        shell.open_at_start(&ctx, vec![restored.clone()], None);
        probe.queue.lock().unwrap().push(BAD_LINK.into());
        shell.receive(&ctx);
        let now = Instant::now();
        shell.settle_start(now);
        shell.settle_start(now + START_QUIET);
        assert!(shell.received.try_recv().is_err(), "the Open panel too");
        // Not covered by the document restored after it.
        let viewports = shown(&shell, &ctx);
        assert_eq!(viewports[&id_of(&restored)].builder.active, Some(false));
        let first = first_frame(&shell, &ctx, id_of(&restored));
        assert!(commands_to(&first, id_of(Path::new(BAD_LINK))).contains(&ViewportCommand::Focus));
    }

    #[test]
    fn no_document_by_the_deadline_shows_the_open_panel_once() {
        let now = Instant::now();
        let mut panel = StartPanel::wanted();
        assert!(!panel.due(now), "not before launching has finished");
        assert!(panel.launched(now));
        assert!(!panel.launched(now), "only the first launch counts");
        assert!(!panel.due(now + START_QUIET / 2));
        assert!(panel.due(now + START_QUIET));
        assert!(!panel.due(now + START_QUIET * 2));
    }

    #[test]
    fn a_document_before_the_deadline_shows_no_panel() {
        let now = Instant::now();
        let mut panel = StartPanel::wanted();
        panel.launched(now);
        panel.opened();
        assert!(!panel.due(now + START_QUIET));
        // Opened during launching: nothing to wake for.
        let mut early = StartPanel::wanted();
        early.opened();
        assert!(!early.launched(now));
        assert!(!early.due(now + START_QUIET));
    }

    #[test]
    fn a_panel_wanted_again_after_restoring_comes_when_launching_settles() {
        let now = Instant::now();
        let mut panel = StartPanel::wanted();
        // Restored documents started loading before launching finished.
        panel.opened();
        assert!(!panel.launched(now));
        // None opened, before launching has settled: wake then.
        assert_eq!(panel.restore(true, now), Some(START_QUIET));
        assert!(!panel.due(now));
        assert!(panel.due(now + START_QUIET));
        // After it has settled: due at once, nothing to wake for.
        let mut late = StartPanel::wanted();
        late.opened();
        late.launched(now);
        assert_eq!(late.restore(true, now + START_QUIET * 2), None);
        assert!(late.due(now + START_QUIET * 2));
    }

    #[test]
    fn a_file_on_the_command_line_shows_no_panel() {
        let now = Instant::now();
        let mut panel = StartPanel::default();
        assert!(!panel.launched(now));
        assert!(!panel.due(now + START_QUIET));
    }

    #[test]
    fn opened_with_nothing_the_shell_asks_for_the_open_panel_once_settled() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None).with_open_panel_at_start();
        let now = Instant::now();
        shell.settle_start(now);
        assert!(shell.received.try_recv().is_err());
        shell.settle_start(now + START_QUIET);
        assert!(matches!(shell.received.try_recv(), Ok(Request::OpenPanel)));
        shell.settle_start(now + START_QUIET * 2);
        assert!(shell.received.try_recv().is_err());
    }

    #[test]
    fn a_finder_open_while_launching_means_no_open_panel() {
        let ctx = egui::Context::default();
        let probe = IncomingProbe::default();
        let mut shell = shell_with(&ctx, None)
            .with_open_panel_at_start()
            .with_incoming(probe.incoming());
        let now = Instant::now();
        shell.settle_start(now);
        probe.queue.lock().unwrap().push(fixture("text.pdf").into());
        shell.receive(&ctx);
        shell.settle_start(now + START_QUIET);
        assert!(shell.received.try_recv().is_err());
        assert_eq!(shell.open_paths().len(), 1);
    }

    /// Runs a root pass in which `focused` is the focused window.
    fn focus(ctx: &egui::Context, focused: Option<ViewportId>) {
        let mut viewports = egui::ViewportIdMap::default();
        viewports.insert(ViewportId::ROOT, egui::ViewportInfo::default());
        if let Some(id) = focused {
            viewports.insert(
                id,
                egui::ViewportInfo {
                    focused: Some(true),
                    ..Default::default()
                },
            );
        }
        let output = ctx.run_ui(
            RawInput {
                viewports,
                ..Default::default()
            },
            |_| {},
        );
        output.drop_without_applying_deltas();
    }

    /// The window of `path`, or of a link that couldn't be read.
    fn id_of(path: &Path) -> ViewportId {
        if path.to_str().is_some_and(|text| text.contains("://")) {
            return Windows::<Window>::id_for(path);
        }
        Windows::<Window>::id_for(&Windows::<Window>::canonical(path))
    }

    /// The actions each window was asked to carry out, in open order.
    fn queued(shell: &Shell) -> Vec<Vec<noido_core::Action>> {
        shell
            .windows
            .iter()
            .map(|(_, window)| lock(&window.pane).app().unwrap().queued().to_vec())
            .collect()
    }

    #[test]
    fn open_from_the_menu_asks_for_the_open_panel() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None);
        shell.menu(&ctx, MenuCommand::Open);
        assert!(matches!(shell.received.try_recv(), Ok(Request::OpenPanel)));
        handle_now(&mut shell, &ctx, open(fixture("text.pdf"), None));
        shell.menu(&ctx, MenuCommand::Open);
        assert!(matches!(shell.received.try_recv(), Ok(Request::OpenPanel)));
    }

    #[test]
    fn a_reopen_shows_the_open_panel_only_with_no_window() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None);
        shell.menu(&ctx, MenuCommand::Reopen);
        assert!(matches!(shell.received.try_recv(), Ok(Request::OpenPanel)));
        // A minimized window counts: AppKit brings it back itself.
        handle_now(&mut shell, &ctx, open(fixture("text.pdf"), None));
        shell.menu(&ctx, MenuCommand::Reopen);
        assert!(shell.received.try_recv().is_err());
    }

    #[test]
    fn settings_and_document_info_go_to_the_focused_window() {
        use noido_core::Action;
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None);
        let (a, b) = (fixture("text.pdf"), fixture("two-pages.pdf"));
        handle_now(&mut shell, &ctx, open(a, None));
        handle_now(&mut shell, &ctx, open(b.clone(), None));
        focus(&ctx, Some(id_of(&b)));
        shell.menu(&ctx, MenuCommand::Settings);
        shell.menu(&ctx, MenuCommand::EditPresets);
        shell.menu(&ctx, MenuCommand::DocumentInfo);
        assert_eq!(
            queued(&shell),
            vec![
                vec![],
                vec![
                    Action::OpenSettings,
                    Action::EditPresets,
                    Action::ShowDocumentInfo
                ]
            ]
        );
        assert!(ctx.has_requested_repaint_for(&id_of(&b)));
    }

    #[test]
    fn settings_and_document_info_with_no_focused_window_do_nothing() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None);
        shell.menu(&ctx, MenuCommand::Settings);
        shell.menu(&ctx, MenuCommand::DocumentInfo);
        handle_now(&mut shell, &ctx, open(fixture("text.pdf"), None));
        focus(&ctx, None);
        shell.menu(&ctx, MenuCommand::Settings);
        shell.menu(&ctx, MenuCommand::DocumentInfo);
        assert_eq!(queued(&shell), vec![Vec::<noido_core::Action>::new()]);
        assert!(shell.received.try_recv().is_err());
    }

    /// Runs a frame of the window `id`, which has the focus or not.
    fn frame_of(shell: &Shell, ctx: &egui::Context, id: ViewportId, focused: bool) {
        let callback = shown(shell, ctx)[&id].viewport_ui_cb.clone().unwrap();
        crate::configure(ctx);
        let info = egui::ViewportInfo {
            focused: Some(focused),
            ..Default::default()
        };
        let input = RawInput {
            viewport_id: id,
            viewports: std::iter::once((id, info)).collect(),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| callback(ui))
            .drop_without_applying_deltas();
    }

    #[test]
    fn the_menu_hears_whether_the_focused_window_has_its_document() {
        let ctx = egui::Context::default();
        let said: Arc<Mutex<Vec<bool>>> = Arc::default();
        let (shell, jobs, _) = held_shell(&ctx);
        let mut shell = shell.with_document_said({
            let said = said.clone();
            Arc::new(move |document| said.lock().unwrap().push(document))
        });
        let (_dir, gone) = absent("gone.pdf");
        let path = fixture("text.pdf");
        shell.open(&ctx, &path, None, None);
        shell.open(&ctx, &gone, None, None);
        let id = id_of(&path);
        let failed = id_of(&gone);
        let heard = || std::mem::take(&mut *said.lock().unwrap());
        frame_of(&shell, &ctx, id, true);
        assert_eq!(heard(), [false], "opening");
        finish(&jobs, 0);
        finish(&jobs, 0);
        shell.receive(&ctx);
        // The frame the finished load asks for, the focus where it was.
        assert!(ctx.has_requested_repaint_for(&id));
        frame_of(&shell, &ctx, id, true);
        assert_eq!(heard(), [true], "open");
        frame_of(&shell, &ctx, failed, false);
        assert!(
            heard().is_empty(),
            "a window without the focus says nothing"
        );
        frame_of(&shell, &ctx, failed, true);
        assert_eq!(heard(), [false], "cannot open");
    }

    #[test]
    fn menu_commands_are_taken_in_with_the_rest() {
        let ctx = egui::Context::default();
        let queue: Arc<Mutex<Vec<MenuCommand>>> = Arc::default();
        let mut shell = shell_with(&ctx, None).with_menu({
            let queue = queue.clone();
            Box::new(move || std::mem::take(&mut *queue.lock().unwrap()))
        });
        let path = fixture("text.pdf");
        handle_now(&mut shell, &ctx, open(path.clone(), None));
        focus(&ctx, Some(id_of(&path)));
        queue.lock().unwrap().push(MenuCommand::Settings);
        shell.receive(&ctx);
        assert_eq!(queued(&shell), vec![vec![noido_core::Action::OpenSettings]]);
        assert!(queue.lock().unwrap().is_empty());
    }

    #[test]
    fn the_named_file_is_opened_once_in_its_restored_place() {
        let ctx = egui::Context::default();
        let (a, b) = (fixture("text.pdf"), fixture("two-pages.pdf"));
        // The same file by another spelling counts as the same.
        let again = fixture("../fixtures/text.pdf");
        for (restored, named, opened) in [
            (vec![&a, &b], None, vec![&a, &b]),
            (vec![], Some(&a), vec![&a]),
            (vec![&a, &b], Some(&again), vec![&a, &b]),
            (vec![&a], Some(&b), vec![&a, &b]),
        ] {
            let (mut shell, jobs, _) = held_shell(&ctx);
            let named = named.map(|path| (path.clone(), None, recorder().0));
            shell.open_at_start(&ctx, restored.into_iter().cloned().collect(), named);
            assert_eq!(
                shell.loading.iter().map(|(p, _)| p).collect::<Vec<_>>(),
                opened
            );
            assert_eq!(jobs.lock().unwrap().len(), opened.len());
        }
    }

    /// A shell whose loads wait for the test, and whose files' real paths
    /// come late: not while the gate is locked. Lock it over the open, or
    /// the path may be there at once.
    fn shell_on_a_busy_share(ctx: &egui::Context) -> (Shell, Jobs, Arc<Mutex<()>>) {
        let (mut shell, jobs, _) = held_shell(ctx);
        let gate: Arc<Mutex<()>> = Arc::default();
        let closed = gate.clone();
        shell.look_up = Arc::new(move |path| {
            drop(lock(&closed));
            Windows::<Window>::canonical(path)
        });
        shell.look_up_wait = Duration::ZERO;
        (shell, jobs, gate)
    }

    /// A file and a link to it, both by their whole paths.
    #[cfg(unix)]
    fn linked() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let (dir, real) = absent("real.pdf");
        std::fs::write(&real, b"x").unwrap();
        let link = real.with_file_name("link.pdf");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        (dir, real, link)
    }

    #[cfg(unix)]
    #[test]
    fn a_window_does_not_wait_for_its_files_real_path() {
        let ctx = egui::Context::default();
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (shell, jobs, gate) = shell_on_a_busy_share(&ctx);
        let mut shell = shell.with_open_list(store.clone());
        let (_dir, real, link) = linked();
        let busy = gate.lock().unwrap();
        shell.open(&ctx, &link, None, None);
        let (id, window) = shell.windows.iter().next().expect("no window");
        assert_eq!(window.title, "link.pdf — noido");
        assert!(lock(&window.pane).is_opening());
        drop(busy);
        finish(&jobs, 0);
        shell.receive(&ctx);
        // The same window from there on, for the real file.
        assert_eq!(shell.open_paths(), vec![real.clone()]);
        assert_eq!(store.recent(), vec![real.clone()]);
        assert_eq!(shell.windows.find(&real), Some(id));
        assert_eq!(shell.windows.find(&link), Some(id));
    }

    /// Many files opened at once from a slow share take no longer than one.
    #[cfg(unix)]
    #[test]
    fn files_that_come_together_are_looked_up_side_by_side() {
        let ctx = egui::Context::default();
        let (mut shell, _jobs, _) = held_shell(&ctx);
        let files: Vec<_> = (0..3).map(|_| linked()).collect();
        let mut sent: Vec<_> = (files.iter())
            .map(|(_, _, link)| link.clone().into_os_string())
            .collect();
        // Each is answered once all are asked for.
        let asked = Arc::new((Mutex::new(0), std::sync::Condvar::new()));
        let alone = Arc::new(Mutex::new(false));
        let waited_in_vain = alone.clone();
        shell.look_up = Arc::new(move |path| {
            let (count, more) = &*asked;
            let mut count = lock(count);
            *count += 1;
            more.notify_all();
            let guard = Duration::from_secs(30);
            let waited = more.wait_timeout_while(count, guard, |count| *count < 3);
            if waited.unwrap().1.timed_out() {
                *lock(&waited_in_vain) = true;
            }
            Windows::<Window>::canonical(path)
        });
        // Longer than the guard: one at a time, they are not given up before
        // that says so.
        shell.look_up_wait = Duration::from_secs(120);
        let mut shell = shell.with_incoming(Incoming {
            take: Box::new(move || std::mem::take(&mut sent)),
        });
        shell.receive(&ctx);
        assert!(!*lock(&alone), "looked up one after another");
        let real: Vec<_> = files.iter().map(|(_, real, _)| real.clone()).collect();
        assert_eq!(shell.windows.paths(), real);
    }

    /// Has `store` know a window of `path` at [`some_frame`].
    #[cfg(unix)]
    fn save_frame(store: &Store, path: &Path) {
        let saved = DocState {
            frame: Some(some_frame()),
            ..crate::app::tests::remembered(0)
        };
        let slot = store.load(DocKey::new(b"x", path)).0;
        store.save(&slot, &saved).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_window_has_its_saved_place_though_its_real_path_comes_late() {
        let ctx = egui::Context::default();
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (_dir, real, _) = linked();
        save_frame(&store, &real);
        let (shell, jobs, gate) = shell_on_a_busy_share(&ctx);
        let mut shell = shell.with_open_list(store);
        let folder = real.parent().unwrap();
        std::fs::create_dir(folder.join("sub")).unwrap();
        let busy = gate.lock().unwrap();
        shell.open(&ctx, &folder.join("./sub/../real.pdf"), None, None);
        let (_, window) = shell.windows.iter().next().unwrap();
        assert_eq!(window.opens_at, Some(some_frame()));
        drop(busy);
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert_eq!(shell.open_paths(), vec![real]);
        let (_, window) = shell.windows.iter().next().unwrap();
        assert_eq!(window.opens_at, Some(some_frame()));
    }

    /// `..` after a linked folder leads out of the folder linked to: the
    /// text alone names another file, which may only lend its window's place.
    #[cfg(unix)]
    #[test]
    fn a_way_out_of_a_linked_folder_opens_the_file_it_leads_to() {
        let ctx = egui::Context::default();
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (_dir, other, _) = linked();
        let (_elsewhere, real, _) = linked();
        save_frame(&store, &other);
        std::fs::create_dir(real.with_file_name("sub")).unwrap();
        let folder = other.with_file_name("folder");
        std::os::unix::fs::symlink(real.with_file_name("sub"), &folder).unwrap();
        let given = folder.join("../real.pdf");
        let (shell, jobs, gate) = shell_on_a_busy_share(&ctx);
        let mut shell = shell.with_open_list(store);
        let loaded = Arc::new(Mutex::new(Vec::new()));
        shell.open_doc = Arc::new({
            let loaded = loaded.clone();
            move |path, real, _, _| {
                lock(&loaded).push((path.to_owned(), real.to_owned()));
                Ok(blank_app())
            }
        });
        let busy = gate.lock().unwrap();
        shell.open(&ctx, &given, None, None);
        assert_eq!(shell.open_paths(), vec![given.clone()]);
        // A file of its own: not taken for the one already opening.
        shell.open(&ctx, &other, None, None);
        assert_eq!(shell.windows.iter().count(), 2);
        drop(busy);
        finish(&jobs, 0);
        shell.receive(&ctx);
        let (_, window) = shell.windows.iter().next().unwrap();
        assert!(lock(&window.pane).app().is_some());
        assert_eq!(*lock(&loaded), [(given, real.clone())]);
        assert_eq!(shell.open_paths(), vec![real, other]);
    }

    /// Behind one that used up the wait.
    #[test]
    fn a_real_path_that_is_there_is_taken_past_the_deadline() {
        let (given, real) = (Path::new("/given.pdf"), PathBuf::from("/real.pdf"));
        let over = Instant::now();
        let (tx, there) = mpsc::channel();
        tx.send(real.clone()).unwrap();
        let found = found_by(given, there, over);
        assert_eq!(found.path, real);
        assert!(found.later.is_none());
        let (tx, late) = mpsc::channel();
        let found = found_by(given, late, over);
        assert_eq!(found.path, std::path::absolute(given).unwrap());
        tx.send(real.clone()).unwrap();
        assert_eq!(found.later.unwrap().recv(), Ok(real));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_found_to_be_open_already_comes_forward_instead() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, gate) = shell_on_a_busy_share(&ctx);
        let (_dir, real, link) = linked();
        shell.open(&ctx, &real, None, None);
        finish(&jobs, 0);
        shell.receive(&ctx);
        let busy = gate.lock().unwrap();
        let (answer, answers) = full_recorder();
        shell.open(&ctx, &link, Some(Target::Page(1)), Some(answer));
        assert_eq!(shell.windows.iter().count(), 2);
        drop(busy);
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert_eq!(shell.windows.iter().count(), 1);
        assert!(document(&shell, &real));
        assert!(shell.loading.is_empty());
        assert!(brought_forward(&shell, &ctx, &real));
        assert_eq!(
            window_of(&shell, &real)
                .unwrap()
                .activation
                .take()
                .unwrap()
                .target,
            Some(Target::Page(1))
        );
        assert_eq!(
            *answers.lock().unwrap(),
            [Answer::Opening { pid: None }, Answer::Forward { pid: None }]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_file_found_to_be_opening_already_waits_for_that_load() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, gate) = shell_on_a_busy_share(&ctx);
        let (_dir, real, link) = linked();
        let (first, told_first) = recorder();
        let (second, told_second) = recorder();
        let busy = gate.lock().unwrap();
        shell.open(&ctx, &real, None, Some(first));
        shell.open(&ctx, &link, None, Some(second));
        drop(busy);
        // The second worker is the first to get anywhere.
        finish(&jobs, 1);
        shell.receive(&ctx);
        assert_eq!(shell.windows.iter().count(), 1);
        assert!(opening(&shell, &real));
        assert!(told_second.lock().unwrap().is_empty());
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert!(document(&shell, &real));
        assert_eq!(*told_first.lock().unwrap(), [Answer::Opened { pid: None }]);
        assert_eq!(
            *told_second.lock().unwrap(),
            [Answer::Forward { pid: None }]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_file_found_to_have_failed_before_replaces_that_window() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, gate) = shell_on_a_busy_share(&ctx);
        let (_dir, real, link) = linked();
        std::fs::remove_file(&real).unwrap();
        shell.open(&ctx, &real, None, None);
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert!(failed(&shell, &real));
        std::fs::write(&real, b"back").unwrap();
        let busy = gate.lock().unwrap();
        shell.open(&ctx, &link, None, None);
        drop(busy);
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert_eq!(shell.windows.iter().count(), 1);
        assert_eq!(shell.open_paths(), vec![real]);
    }

    #[cfg(unix)]
    #[test]
    fn a_load_is_given_the_real_path_and_asks_for_it_once() {
        for late in [false, true] {
            let ctx = egui::Context::default();
            let (mut shell, jobs, gate) = shell_on_a_busy_share(&ctx);
            let (_dir, real, link) = linked();
            let asked = Arc::new(AtomicUsize::new(0));
            let look_up = shell.look_up.clone();
            shell.look_up = Arc::new({
                let asked = asked.clone();
                move |path| {
                    asked.fetch_add(1, Ordering::SeqCst);
                    look_up(path)
                }
            });
            let given = Arc::new(Mutex::new(Vec::new()));
            shell.open_doc = Arc::new({
                let given = given.clone();
                move |path, real, _, _| {
                    lock(&given).push((path.to_owned(), real.to_owned()));
                    Err("not now".to_owned())
                }
            });
            if late {
                let busy = gate.lock().unwrap();
                shell.open(&ctx, &link, None, None);
                drop(busy);
            } else {
                shell.look_up_wait = Duration::from_secs(30);
                shell.open(&ctx, &link, None, None);
            }
            finish(&jobs, 0);
            assert_eq!(*lock(&given), [(link, real)], "late: {late}");
            assert_eq!(asked.load(Ordering::SeqCst), 1, "late: {late}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_window_opened_by_a_link_loads_again_as_itself() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, gate) = shell_on_a_busy_share(&ctx);
        let (_dir, real, link) = linked();
        shell.open_doc = Arc::new(|_, _, _, _| Err("not now".to_owned()));
        let busy = gate.lock().unwrap();
        shell.open(&ctx, &link, None, None);
        drop(busy);
        finish(&jobs, 0);
        shell.receive(&ctx);
        let (id, _) = shell.windows.iter().next().unwrap();
        let (answer, answers) = recorder();
        shell.open(&ctx, &real, None, Some(answer));
        // Closed before it is open, it is given up.
        shell.handle(&ctx, Request::Closed(id));
        assert!(shell.loading.is_empty());
        assert!(matches!(
            &answers.lock().unwrap()[..],
            [Answer::Failed(e)] if e.contains(GIVEN_UP)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_failed_opens_in_its_window_the_second_time() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, gate) = shell_on_a_busy_share(&ctx);
        let (_dir, real, link) = linked();
        std::fs::remove_file(&real).unwrap();
        // Known by its real path once tried, though it isn't there.
        let known = real.clone();
        let closed = gate.clone();
        shell.look_up = Arc::new(move |_| {
            drop(lock(&closed));
            known.clone()
        });
        let busy = gate.lock().unwrap();
        shell.open(&ctx, &link, None, None);
        drop(busy);
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert!(lock(&shell.windows.iter().next().unwrap().1.pane).is_failed());
        std::fs::write(&real, b"back").unwrap();
        let (first, told_first) = recorder();
        let (second, told_second) = recorder();
        let busy = gate.lock().unwrap();
        shell.open(&ctx, &link, None, Some(first));
        drop(busy);
        // Asked for by its real path meanwhile, it waits for the same load.
        shell.look_up_wait = Duration::from_secs(30);
        shell.open(&ctx, &real, None, Some(second));
        assert!(told_second.lock().unwrap().is_empty());
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert_eq!(shell.windows.iter().count(), 1);
        let (_, window) = shell.windows.iter().next().unwrap();
        assert!(lock(&window.pane).app().is_some());
        assert_eq!(*told_first.lock().unwrap(), [Answer::Opened { pid: None }]);
        assert_eq!(
            *told_second.lock().unwrap(),
            [Answer::Forward { pid: None }]
        );
    }

    /// The saved list can hold a link: noido quit before it knew better.
    #[cfg(unix)]
    #[test]
    fn a_restored_link_asked_for_while_it_loads_has_one_window() {
        let ctx = egui::Context::default();
        let (mut shell, jobs, _) = held_shell(&ctx);
        let (_dir, real, link) = linked();
        // The worker's own word on the path is given by hand, before the open.
        shell.look_up = Arc::new(Path::to_path_buf);
        shell.open_all_quietly(std::slice::from_ref(&link));
        let load = shell.loading[0].1.id;
        shell.handle(
            &ctx,
            Request::Resolved {
                load,
                real: real.clone(),
            },
        );
        shell.open(&ctx, &link, None, None);
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert_eq!(shell.windows.iter().count(), 1);
        assert_eq!(shell.open_paths(), vec![real]);
    }

    #[cfg(unix)]
    #[test]
    fn a_restored_file_found_to_be_the_named_one_is_opened_once() {
        let ctx = egui::Context::default();
        for named_first in [true, false] {
            let (mut shell, jobs, gate) = shell_on_a_busy_share(&ctx);
            let (_dir, real, link) = linked();
            let (answer, answers) = recorder();
            let busy = gate.lock().unwrap();
            shell.open_at_start(&ctx, vec![real.clone()], Some((link, None, answer)));
            drop(busy);
            finish(&jobs, usize::from(named_first));
            shell.receive(&ctx);
            finish(&jobs, 0);
            shell.receive(&ctx);
            assert_eq!(shell.windows.iter().count(), 1, "{named_first}");
            assert_eq!(shell.open_paths(), vec![real]);
            assert_eq!(answers.lock().unwrap().len(), 1);
        }
    }

    #[test]
    fn the_recent_files_are_offered_before_they_are_looked_for() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (_dir, gone) = absent("gone.pdf");
        let there = fixture("text.pdf");
        store.note_recent(&gone).unwrap();
        store.note_recent(&there).unwrap();
        let ctx = egui::Context::default();
        let (shell, jobs, _) = held_shell(&ctx);
        let mut shell = shell.with_open_list(store);
        assert_eq!(shell.recent, vec![there.clone(), gone.clone()]);
        assert_eq!(jobs.lock().unwrap().len(), 1, "looked for on the spot");
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert_eq!(shell.recent, vec![there.clone()]);
        // Back again, and found at the next look, after an open.
        std::fs::write(&gone, b"x").unwrap();
        shell.open(&ctx, &there, None, None);
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert_eq!(shell.recent, vec![there.clone()], "not before it is found");
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert_eq!(shell.recent, vec![there, gone]);
    }

    #[test]
    fn a_file_just_opened_is_offered_whatever_an_earlier_look_found() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (_dir, path) = absent("back.pdf");
        store.note_recent(&path).unwrap();
        let ctx = egui::Context::default();
        let (shell, jobs, _) = held_shell(&ctx);
        // Its share isn't mounted; the first look has yet to say so.
        let mut shell = shell.with_open_list(store);
        let slow = jobs.lock().unwrap().remove(0);
        shell.handle(&ctx, Request::ClearRecent);
        shell.gone = vec![path.clone()];
        std::fs::write(&path, b"x").unwrap();
        shell.open(&ctx, &path, None, None);
        finish(&jobs, 0);
        shell.receive(&ctx);
        assert_eq!(shell.recent, vec![path.clone()], "still taken for gone");
        // The first look, only now done, found it missing.
        std::fs::remove_file(&path).unwrap();
        slow();
        shell.receive(&ctx);
        assert_eq!(shell.recent, vec![path], "an old look counted");
    }

    #[test]
    fn a_restored_file_that_is_gone_is_skipped() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None);
        let (a, b) = (fixture("text.pdf"), fixture("two-pages.pdf"));
        shell.open_all_quietly(&[a.clone(), fixture("gone.pdf"), b.clone()]);
        shell.receive(&ctx);
        assert_eq!(
            shell.open_paths(),
            vec![
                Windows::<Window>::canonical(&a),
                Windows::<Window>::canonical(&b)
            ]
        );
    }

    #[test]
    fn restored_documents_mean_no_open_panel() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None).with_open_panel_at_start();
        shell.open_all_quietly(&[fixture("text.pdf")]);
        shell.receive(&ctx);
        let now = Instant::now();
        shell.settle_start(now);
        shell.settle_start(now + START_QUIET);
        assert!(shell.received.try_recv().is_err());
    }

    #[test]
    fn nothing_restored_keeps_the_open_panel() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None).with_open_panel_at_start();
        shell.open_all_quietly(&[fixture("gone.pdf")]);
        shell.receive(&ctx);
        let now = Instant::now();
        shell.settle_start(now);
        shell.settle_start(now + START_QUIET);
        assert!(matches!(shell.received.try_recv(), Ok(Request::OpenPanel)));
    }

    #[test]
    fn on_exit_records_the_open_documents_in_the_store() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None).with_open_list(Store::at(dir.path()));
        let (a, b) = (fixture("text.pdf"), fixture("two-pages.pdf"));
        handle_now(&mut shell, &ctx, open(a.clone(), None));
        handle_now(&mut shell, &ctx, open(b.clone(), None));
        eframe::App::on_exit(&mut shell);
        assert_eq!(
            Store::at(dir.path()).load_open(),
            vec![
                Windows::<Window>::canonical(&a),
                Windows::<Window>::canonical(&b)
            ]
        );
        let id = id_of(&a);
        shell.handle(&ctx, Request::Closed(id));
        shell.handle(&ctx, Request::Closed(id_of(&b)));
        eframe::App::on_exit(&mut shell);
        assert!(Store::at(dir.path()).load_open().is_empty());
    }

    #[test]
    fn the_native_menu_is_offered_the_whole_name() {
        let name = "x".repeat(80);
        let path = PathBuf::from(format!("/papers/{name}.pdf"));
        let entries = recent_entries(&[path]);
        assert_eq!(entries[0].0, format!("{name}.pdf"));
        assert!(!entries[0].0.contains('…'), "{}", entries[0].0);
    }

    #[test]
    fn opening_a_document_notes_it_as_recent() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None).with_open_list(store.clone());
        let (a, b) = (fixture("text.pdf"), fixture("two-pages.pdf"));
        handle_now(&mut shell, &ctx, open(a.clone(), None));
        handle_now(&mut shell, &ctx, open(b.clone(), None));
        let canonical = |path: &Path| Windows::<Window>::canonical(path);
        assert_eq!(store.load_recent(), vec![canonical(&b), canonical(&a)]);
        assert_eq!(shell.recent, store.load_recent());
        // Every window's menu offers them, newest first.
        assert_eq!(shell.windows.iter().count(), 2);
        for (_, window) in shell.windows.iter() {
            let mut pane = lock(&window.pane);
            let app = pane.app().unwrap();
            assert_eq!(
                crate::app::tests::recent_of(app),
                [canonical(&b), canonical(&a)].as_slice()
            );
        }
    }

    #[test]
    fn a_document_restored_at_the_start_is_not_noted_as_recent() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None).with_open_list(store.clone());
        shell.open_all_quietly(&[fixture("text.pdf")]);
        shell.receive(&ctx);
        assert_eq!(shell.open_paths().len(), 1);
        assert!(store.load_recent().is_empty());
    }

    #[test]
    fn clearing_recent_files_empties_the_store_and_the_list() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None).with_open_list(store.clone());
        handle_now(&mut shell, &ctx, open(fixture("text.pdf"), None));
        assert_eq!(store.load_recent().len(), 1);
        handle_now(&mut shell, &ctx, Request::ClearRecent);
        assert!(store.load_recent().is_empty());
        assert!(shell.recent.is_empty());
        // The window's menu stops offering them.
        let (_, window) = shell.windows.iter().next().unwrap();
        let mut pane = lock(&window.pane);
        let app = pane.app().unwrap();
        assert!(crate::app::tests::recent_of(app).is_empty());
    }

    #[test]
    fn a_shell_started_with_a_file_asks_for_no_open_panel() {
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, None);
        let now = Instant::now();
        shell.settle_start(now);
        shell.settle_start(now + START_QUIET);
        assert!(shell.received.try_recv().is_err());
    }

    /// Sets the frame the window `id` was last seen with.
    fn seen_at(shell: &Shell, id: ViewportId, frame: Frame) {
        let (_, window) = shell.windows.iter().find(|(i, _)| *i == id).unwrap();
        lock(&window.pane).app().unwrap().capture_frame(frame);
    }

    fn some_frame() -> Frame {
        Frame {
            x: Some(40.0),
            y: Some(60.0),
            width: 700.0,
            height: 800.0,
            maximized: false,
        }
    }

    #[test]
    fn closing_a_window_keeps_its_frame() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let store = Store::at(dir.path());
        let mut shell = shell_with(&ctx, Some(store.clone()));
        let path = fixture("text.pdf");
        handle_now(&mut shell, &ctx, open(path.clone(), None));
        let id = id_of(&path);
        seen_at(&shell, id, some_frame());
        shell.handle(&ctx, Request::Closed(id));
        let saved = store.load(DocKey::new(b"x", &path)).1.unwrap();
        assert_eq!(saved.frame, Some(some_frame()));
    }

    #[test]
    fn quitting_keeps_the_frames() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, Some(Store::at(dir.path())));
        let path = fixture("text.pdf");
        handle_now(&mut shell, &ctx, open(path.clone(), None));
        seen_at(&shell, id_of(&path), some_frame());
        shell.handle(&ctx, Request::Quit);
        let store = Store::at(dir.path());
        let saved = store.load(DocKey::new(b"x", &path)).1.unwrap();
        assert_eq!(saved.frame, Some(some_frame()));
    }

    #[test]
    fn a_window_never_seen_leaves_no_frame() {
        let dir = tempfile::TempDir::new().unwrap();
        let ctx = egui::Context::default();
        let store = Store::at(dir.path());
        let mut shell = shell_with(&ctx, Some(store.clone()));
        let path = fixture("text.pdf");
        handle_now(&mut shell, &ctx, open(path.clone(), None));
        shell.handle(&ctx, Request::Closed(id_of(&path)));
        let saved = store.load(DocKey::new(b"x", &path)).1.unwrap();
        assert_eq!(saved.frame, None);
    }

    #[test]
    fn a_new_document_opens_at_the_last_windows_size() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let other = DocKey::new(b"some other pdf", Path::new("/papers/other.pdf"));
        let saved = DocState {
            frame: Some(Frame::sized(700.0, 800.0)),
            ..crate::app::tests::remembered(0)
        };
        store.save(&store.load(other).0, &saved).unwrap();
        store.flush();
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, Some(Store::at(dir.path()))).with_open_list(store);
        handle_now(&mut shell, &ctx, open(fixture("text.pdf"), None));
        let (_, window) = shell.windows.iter().next().unwrap();
        assert_eq!(window.opens_at, Some(Frame::sized(700.0, 800.0)));
    }

    #[test]
    fn a_document_opens_at_its_saved_frame() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let path = fixture("text.pdf");
        let frame = Frame {
            x: Some(40.0),
            y: Some(60.0),
            width: 700.0,
            height: 800.0,
            maximized: false,
        };
        let saved = DocState {
            frame: Some(frame),
            ..crate::app::tests::remembered(0)
        };
        store
            .save(&store.load(DocKey::new(b"x", &path)).0, &saved)
            .unwrap();
        store.flush();
        let ctx = egui::Context::default();
        let mut shell = shell_with(&ctx, Some(Store::at(dir.path()))).with_open_list(store);
        handle_now(&mut shell, &ctx, open(path.clone(), None));
        let (_, window) = shell.windows.iter().next().unwrap();
        assert_eq!(window.opens_at, Some(frame));
    }
}
