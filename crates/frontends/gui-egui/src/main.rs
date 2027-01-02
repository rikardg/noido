//! `noido <file.pdf>`: open a document in the egui frontend; also
//! `noido 'noido:///path/file.pdf#page=12'` and `noido file.pdf --page 12`.

#![cfg_attr(
    test,
    allow(clippy::disallowed_methods, reason = "tests make their own files")
)]

mod app;
mod app_bundle;
mod desktop;
mod desktop_recents;
mod document;
mod failure;
mod feed;
mod frame;
mod icon;
mod icons;
mod image;
mod info;
mod instance;
mod interrupt;
mod leave;
mod links;
mod load;
mod note_cards;
mod notes;
mod open;
mod page_number;
mod pagelet;
mod pane;
mod presets;
mod relayout;
mod rotation_menu;
mod search;
mod search_field;
mod select;
mod settings;
mod shell;
mod shrink;
mod sidebar;
#[cfg_attr(target_os = "macos", allow(dead_code))]
mod single;
mod theme;
mod titlebar;
mod typesetting;
mod watch;
mod windows;

use std::ffi::OsString;
use std::path::Path;
#[cfg(any(target_os = "macos", test))]
use std::path::PathBuf;
use std::process::ExitCode;
#[cfg(target_os = "macos")]
use std::time::Duration;

use clap::Parser;
use eframe::egui;
use noido_core::{Opening, Target, parse_argument};
use noido_state::Store;

/// The smallest window in which the title bar's controls all fit.
const MIN_WINDOW_SIZE: [f32; 2] = [480.0, 300.0];

/// The size a window opens with when nothing says otherwise.
const DEFAULT_WINDOW_SIZE: [f32; 2] = [900.0, 1100.0];

/// UI points scrolled per mouse wheel step (egui's default is 40).
const WHEEL_SCROLL_SPEED: f32 = 125.0;

/// How long a terminal launch waits for the app it started to listen.
#[cfg(target_os = "macos")]
const START_WAIT: Duration = Duration::from_secs(5);

/// How long a launch waits for a quitting app to end.
#[cfg(target_os = "macos")]
const QUIT_WAIT: Duration = Duration::from_secs(10);

/// How often it checks, in either wait.
#[cfg(target_os = "macos")]
const START_POLL: Duration = Duration::from_millis(50);

/// What a launch says when the app has not ended by then.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const STILL_QUITTING: &str = "noido is still quitting; try again";

#[derive(Parser)]
#[command(
    name = "noido",
    version = env!("NOIDO_VERSION"),
    about = "Reader and note taker for PDFs, comics, EPUB and markdown",
    group = clap::ArgGroup::new("install_or_uninstall").args(["install", "uninstall"])
)]
struct Args {
    /// PDF, CBZ, EPUB, markdown or text file, or a file: or noido: link, to
    /// open
    #[cfg_attr(
        target_os = "macos",
        arg(required_unless_present_any = ["install", "uninstall", "app_bundle", "foreground"])
    )]
    #[cfg_attr(
        not(target_os = "macos"),
        arg(required_unless_present_any = ["install", "uninstall"])
    )]
    path: Option<OsString>,
    /// Page to open at, from 1
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..),
          conflicts_with_all = ["install", "uninstall"])]
    page: Option<u32>,
    /// Add noido to the desktop's apps, so the file manager offers it
    #[arg(long, conflicts_with_all = ["path", "uninstall"])]
    install: bool,
    /// Remove what --install added
    #[arg(long, conflicts_with = "path")]
    uninstall: bool,
    /// Don't ask for confirmation
    #[arg(short, long, requires = "install_or_uninstall")]
    yes: bool,
    /// Build an ad-hoc signed noido.app in DIR
    // Its conflicts are all here: clap applies them both ways, and the other
    // arguments can't name one that isn't there off macOS.
    #[cfg(target_os = "macos")]
    #[arg(long, value_name = "DIR",
          conflicts_with_all = ["path", "page", "install", "uninstall", "foreground"])]
    app_bundle: Option<PathBuf>,
    /// Run in this terminal, which Ctrl-C quits, instead of in the
    /// background (macOS; elsewhere noido always does)
    #[arg(long, conflicts_with_all = ["install", "uninstall"])]
    foreground: bool,
}

/// Drops the `-psn_…` argument older Finders add to a launch.
fn without_psn(args: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    args.into_iter()
        .filter(|a| !a.as_encoded_bytes().starts_with(b"-psn_"))
        .collect()
}

/// A launch from Finder: no argument but the program name, from inside a
/// bundle. The documents come as an Apple event, not as arguments.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn is_finder_launch(args: &[OsString], exe: &Path) -> bool {
    args.len() == 1 && app_bundle::bundle_of(exe).is_some()
}

/// Why a launch failed.
#[derive(Debug, PartialEq)]
enum LaunchError {
    /// Nobody has been told yet, and no event loop has been made.
    Untold(String),
    /// noido can have no window, to say it in either: winit makes one event
    /// loop per process, and it has been made, or can't be.
    NoWindow(String),
    /// The reader has seen why: only the exit status is left to give.
    Told,
}

impl From<String> for LaunchError {
    fn from(message: String) -> Self {
        LaunchError::Untold(message)
    }
}

/// noido's window, or the event loop it needs, couldn't be made.
fn no_window(error: impl std::fmt::Display) -> LaunchError {
    LaunchError::NoWindow(format!("cannot open window: {error}"))
}

fn main() -> ExitCode {
    // First, while there are no other threads.
    noido_engine::share_one_heap();
    let args = without_psn(std::env::args_os());
    #[cfg(target_os = "macos")]
    if let Ok(exe) = std::env::current_exe()
        && is_finder_launch(&args, &exe)
    {
        return exit_code(run_from_finder(&exe));
    }
    let args = Args::parse_from(args);
    #[cfg(target_os = "macos")]
    if let Some(dir) = &args.app_bundle {
        return exit_code(app_bundle::app_bundle(dir).map_err(Into::into));
    }
    let result = match &args.path {
        #[cfg(target_os = "macos")]
        _ if args.install => app_bundle::install(args.yes).map_err(Into::into),
        #[cfg(target_os = "macos")]
        _ if args.uninstall => app_bundle::uninstall(args.yes).map_err(Into::into),
        #[cfg(not(target_os = "macos"))]
        _ if args.install => desktop::install(args.yes).map_err(Into::into),
        #[cfg(not(target_os = "macos"))]
        _ if args.uninstall => desktop::uninstall(args.yes).map_err(Into::into),
        #[cfg(target_os = "macos")]
        Some(_) => launch(&args),
        #[cfg(target_os = "macos")]
        None if args.foreground => run(None, true),
        #[cfg(not(target_os = "macos"))]
        Some(_) => launch(&args),
        None => unreachable!("clap requires a file without --install or --uninstall"),
    };
    exit_code(result)
}

/// Opens what the launch names. If it doesn't come to a window of the
/// app's (a malformed link, an app that doesn't answer or can't be started),
/// the reason gets one of the launch's own as well as being returned: from
/// the desktop, stderr is nobody's to read.
fn launch(args: &Args) -> Result<(), LaunchError> {
    show_failure(open_launch(args), failure::report)
}

/// Opens the document `args` names, and goes to the page it asked for.
#[cfg(target_os = "macos")]
fn open_launch(args: &Args) -> Result<(), LaunchError> {
    let opening = opening(args)?;
    hint_if_stale();
    run(Some(opening), args.foreground)
}

/// Opens the document `args` names, in a process of its own.
#[cfg(not(target_os = "macos"))]
fn open_launch(args: &Args) -> Result<(), LaunchError> {
    run(opening(args)?)
}

/// `result`, with a launch's failure handed to `show` as well, unless it
/// has been told or there can be no window: a window of noido's own, `exit_code`'s line on stderr,
/// and the failure's exit status.
fn show_failure(
    result: Result<(), LaunchError>,
    show: impl FnOnce(&str),
) -> Result<(), LaunchError> {
    if let Err(LaunchError::Untold(message)) = &result {
        show(message);
    }
    result
}

/// How noido exits after `result`, which it reports if nobody was told.
fn exit_code(result: Result<(), LaunchError>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if let LaunchError::Untold(message) | LaunchError::NoWindow(message) = error {
                eprintln!("noido: {message}");
            }
            ExitCode::FAILURE
        }
    }
}

/// From a terminal, says when the installed noido.app is another version.
#[cfg(target_os = "macos")]
fn hint_if_stale() {
    let (Ok(exe), Some(home)) = (std::env::current_exe(), std::env::home_dir()) else {
        return;
    };
    if let Some(hint) = app_bundle::hint_if_stale(&exe, &home, env!("NOIDO_VERSION")) {
        eprintln!("noido: {hint}");
    }
}

/// What the command line asks to open: `--page` wins over a link's target.
fn opening(args: &Args) -> Result<Opening, String> {
    let arg = args.path.as_deref().unwrap_or_default();
    let mut opening = parse_argument(arg)?;
    if let Some(page) = args.page {
        opening.target = Some(Target::Page(page as usize - 1));
    }
    Ok(opening)
}

/// Sets up `ctx` as every noido window wants it: the system theme, keys.
pub(crate) fn configure(ctx: &egui::Context) {
    let theme = theme::Theme::from_system();
    theme.install(ctx);
    // Mod +/-/0 zoom the document, not egui's interface.
    ctx.options_mut(|o| {
        o.zoom_with_keyboard = false;
        // Mod+Q quits through noido's keymap, like every other shortcut.
        o.quit_shortcuts.clear();
        // Mouse wheel steps scroll further than egui's default. egui derives
        // Mod+wheel zoom from the same scaled delta, so slow zoom down by the
        // same factor to keep it unchanged.
        let factor = WHEEL_SCROLL_SPEED / o.input_options.line_scroll_speed;
        o.input_options.line_scroll_speed = WHEEL_SCROLL_SPEED;
        o.input_options.scroll_zoom_speed /= factor;
    });
    configure_wheel_zoom(ctx);
}

/// The wheel zooms the document only with Mod down. egui's matcher counts
/// Ctrl as the command key, so on macOS, where Mod is Cmd, Ctrl+wheel would
/// zoom as well; name Cmd alone there.
pub(crate) fn configure_wheel_zoom(ctx: &egui::Context) {
    let mac = ctx.os().is_mac();
    ctx.options_mut(|o| {
        o.input_options.zoom_modifier = if mac {
            egui::Modifiers::MAC_CMD
        } else {
            egui::Modifiers::COMMAND
        };
    });
}

/// On macOS: hands the file to this executable's running app, or starts
/// that app in the background and hands it over; with `foreground`, this
/// launch becomes the app, a hidden root with a window per document. An
/// app that is quitting is waited for, and counts as none running.
#[cfg(target_os = "macos")]
fn run(opening: Option<Opening>, foreground: bool) -> Result<(), LaunchError> {
    use instance::{AppClaim, OpenRequest};

    let exe = std::env::current_exe().map_err(|e| format!("cannot find noido itself: {e}"))?;
    let request = opening.map(|opening| OpenRequest {
        // The running app has another working directory.
        path: std::path::absolute(&opening.path).unwrap_or(opening.path),
        target: opening.target,
    });
    let claim = outwait_quit(
        || instance::claim_app(&exe, request.as_ref(), &noido_macos::activate_pid),
        std::time::Instant::now,
        QUIT_WAIT,
        START_POLL,
    );
    let listener = match claim {
        AppClaim::Running(answer) => {
            let Some(request) = request else {
                eprintln!("noido: noido is running already");
                return Ok(());
            };
            return handed_to_app(&request, answer);
        }
        AppClaim::Quitting => return Err(STILL_QUITTING.to_owned().into()),
        AppClaim::First(listener) => Some(listener),
        // No socket to hand over through: this launch is the app.
        AppClaim::Unavailable => None,
    };
    match (listener, request) {
        (Some(listener), Some(request)) if !foreground => {
            // The app started next binds the address itself.
            drop(listener);
            let answer = start_app(&exe, &request)?;
            handed_to_app(&request, answer)
        }
        (listener, request) => run_app(listener, request, false),
    }
}

/// What `claim` comes to once the app it finds is no longer quitting:
/// asked again every `poll`, for up to `wait` by the clock `now`. That
/// counts from the first claim that found the app quitting: before it, the
/// app may have spent long loading the file. `Quitting` if the app outlasts
/// it.
#[cfg(target_os = "macos")]
fn outwait_quit(
    mut claim: impl FnMut() -> instance::AppClaim,
    mut now: impl FnMut() -> std::time::Instant,
    wait: Duration,
    poll: Duration,
) -> instance::AppClaim {
    let mut since = None;
    loop {
        let claimed = claim();
        if !matches!(claimed, instance::AppClaim::Quitting) {
            return claimed;
        }
        let now = now();
        if now.duration_since(*since.get_or_insert(now)) >= wait {
            return claimed;
        }
        std::thread::sleep(poll);
    }
}

/// Started by Finder: noido.app opened by itself, or for documents, which
/// come as Apple events once the app runs. This launch becomes the app,
/// unless this executable's app runs already (Launch Services normally
/// hands everything to that one instead of starting another).
#[cfg(target_os = "macos")]
fn run_from_finder(exe: &Path) -> Result<(), LaunchError> {
    use instance::AppClaim;

    let listener = match instance::claim_app(exe, None, &|_| {}) {
        AppClaim::Running(_) | AppClaim::Quitting => return Ok(()),
        AppClaim::First(listener) => Some(listener),
        AppClaim::Unavailable => None,
    };
    run_app(listener, None, true)
}

/// Starts this executable's app detached from the terminal and hands it
/// `request` once it listens; `None` if it never answered.
#[cfg(target_os = "macos")]
#[allow(clippy::disallowed_methods, reason = "at launch, before the window")]
fn start_app(
    exe: &Path,
    request: &instance::OpenRequest,
) -> Result<Option<instance::Answer>, String> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let mut child = None;
    let (tell, refused) = std::sync::mpsc::channel();
    if let Some(app) = app_bundle::bundle_of(exe) {
        noido_macos::launch_in_bundle(&app, &["--foreground".into()], move |started| {
            // Nobody listens once the launch has its answer.
            if let Err(why) = started {
                let _ = tell.send(why);
            }
        });
    } else {
        let started = Command::new(exe)
            .arg("--foreground")
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            // Out of the terminal's process group: its Ctrl-C stays here.
            .process_group(0)
            .spawn()
            .map_err(|e| format!("cannot start noido: {e}"))?;
        child = Some(started);
    }
    await_app(
        || instance::send(exe, request, &noido_macos::activate_pid),
        || {
            if let Ok(why) = refused.try_recv() {
                return Some(Ended::NotStarted(why));
            }
            let status = child.as_mut()?.try_wait().ok().flatten()?;
            Some(Ended::Exited(status))
        },
        START_WAIT,
        START_POLL,
    )
}

/// What became of an app a launch tried to start, other than listening.
#[cfg(target_os = "macos")]
enum Ended {
    /// Its process has ended.
    Exited(std::process::ExitStatus),
    /// macOS didn't start it, and says why.
    NotStarted(String),
}

/// Hands a request to the app a launch started, with `send`, once it
/// listens; `ended` says whether it can't come to that. `None` if nothing
/// answered within `wait`. A process that quit well found another app
/// running, which is asked once more; one may be there also when macOS
/// didn't start this one.
#[cfg(target_os = "macos")]
fn await_app(
    mut send: impl FnMut() -> Option<instance::Answer>,
    mut ended: impl FnMut() -> Option<Ended>,
    wait: Duration,
    poll: Duration,
) -> Result<Option<instance::Answer>, String> {
    let start = std::time::Instant::now();
    loop {
        if let Some(answer) = send() {
            return Ok(Some(answer));
        }
        if let Some(ended) = ended() {
            let (another, why) = match ended {
                // Quitting well, it found another app, started by a launch
                // at the same moment: that one listens.
                Ended::Exited(status) => (
                    status.success(),
                    format!("the noido it started quit at once ({status})"),
                ),
                // Nor is this one alone, perhaps.
                Ended::NotStarted(why) => (true, format!("cannot start noido: {why}")),
            };
            if another && let Some(answer) = send() {
                return Ok(Some(answer));
            }
            return Err(why);
        }
        if start.elapsed() >= wait {
            return Ok(None);
        }
        std::thread::sleep(poll);
    }
}

/// How the app the launch became fared, and the file the launch names in it.
#[cfg(target_os = "macos")]
#[derive(Clone, Default)]
struct Outcome {
    /// The shell was made: the root window and its graphics are there.
    up: std::rc::Rc<std::cell::Cell<bool>>,
    /// The file couldn't be opened.
    failed: std::rc::Rc<std::cell::Cell<bool>>,
}

#[cfg(target_os = "macos")]
impl Outcome {
    /// Takes the shell's answer for the file: a failure is said on stderr
    /// at once, its window being up already.
    fn answerer(&self) -> shell::Answerer {
        let failed = self.failed.clone();
        Box::new(move |answer| {
            if let instance::Answer::Failed(message) = answer {
                eprintln!("noido: {message}");
                failed.set(true);
            }
        })
    }

    fn came_up(&self) {
        self.up.set(true);
    }

    /// What the launch comes to when the app ends.
    fn result(&self) -> Result<(), LaunchError> {
        if !self.up.get() {
            // eframe has the reason, and no way to ask for it when the
            // event loop isn't its own.
            Err(no_window(
                "the app's first window or its graphics could not be set up",
            ))
        } else if self.failed.get() {
            Err(LaunchError::Told)
        } else {
            Ok(())
        }
    }
}

/// Runs the app in this process: a hidden root with a window per
/// document, opening `request` first. With `open_panel`, opened with no
/// document, it shows the Open panel unless documents arrive as it starts.
#[cfg(target_os = "macos")]
fn run_app(
    listener: Option<instance::AppListener>,
    request: Option<instance::OpenRequest>,
    open_panel: bool,
) -> Result<(), LaunchError> {
    use std::sync::{Arc, OnceLock};

    use winit::platform::macos::EventLoopBuilderExtMacOS;

    // The scan runs while the event loop, the window and wgpu come up.
    theme::warm_up_fonts();
    let root = egui::ViewportId::ROOT;
    let event_loop = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event()
        // noido's own menu bar takes its place.
        .with_default_menu(false)
        .build()
        .map_err(no_window)?;
    // Between building the event loop and running it, or the documents
    // Finder started the app with are lost. They wait in the queue until
    // the shell's first frame; later ones wake it. The menu goes in here
    // too, before the first window, so the Window menu lists them all.
    let woken: Arc<OnceLock<egui::Context>> = Arc::default();
    let wake = {
        let woken = woken.clone();
        move || {
            if let Some(ctx) = woken.get() {
                ctx.request_repaint_of(root);
            }
        }
    };
    noido_macos::install_open_urls(wake.clone());
    let egui::IconData {
        rgba,
        width,
        height,
    } = icon::app_icon_macos();
    let about = noido_macos::About {
        version: env!("NOIDO_VERSION"),
        icon: noido_macos::Icon {
            rgba,
            width: width as usize,
            height: height as usize,
        },
    };
    noido_macos::install_menu(about, wake);
    let outcome = Outcome::default();
    let (named_outcome, up) = (outcome.clone(), outcome.clone());
    let create = move |ctx: &egui::Context| -> shell::Shell {
        let _ = woken.set(ctx.clone());
        let shared = Arc::new(document::Shared::load());
        let open_list = shared.store.clone();
        let feeds = shared.feeds();
        configure(ctx);
        let theme_live = theme::Live::start(ctx);
        let open_doc: shell::OpenDoc = {
            let ctx = ctx.clone();
            Arc::new(move |path, real, target, viewport| {
                document::open(path, real, target, &ctx, viewport, &shared)
            })
        };
        let mut shell = shell::Shell::new(ctx, open_doc, std::sync::mpsc::channel())
            .with_theme(theme_live)
            .with_feeds(feeds)
            .with_incoming(app::Incoming {
                take: Box::new(noido_macos::take_opened),
            })
            .with_document_said(Arc::new(noido_macos::set_document_shown))
            .with_unhide(Box::new(noido_macos::unhide))
            .with_menu(Box::new(|| {
                use noido_macos::MenuCommand as Native;
                use shell::MenuCommand;
                noido_macos::take_commands()
                    .into_iter()
                    .map(|command| match command {
                        Native::Settings => MenuCommand::Settings,
                        Native::EditPresets => MenuCommand::EditPresets,
                        Native::DocumentInfo => MenuCommand::DocumentInfo,
                        Native::Open => MenuCommand::Open,
                        Native::Reopen => MenuCommand::Reopen,
                        Native::ClearRecent => MenuCommand::ClearRecent,
                        Native::Quit => MenuCommand::Quit,
                    })
                    .collect()
            }));
        if open_panel {
            shell = shell.with_open_panel_at_start();
        }
        if let Some(listener) = listener {
            shell = shell.with_app_requests(listener.serve(document::shared_waker(ctx, root)));
        }
        interrupt::quit_on_interrupt(shell.requests());
        noido_macos::install_quit(shell.saver());
        let restored = open_list
            .as_ref()
            .filter(|_| noido_macos::keeps_windows())
            .map(
                #[allow(clippy::disallowed_methods, reason = "before there is a window")]
                |s| s.load_open(),
            )
            .unwrap_or_default();
        if let Some(store) = open_list {
            shell = shell.with_open_list(store);
        }
        let named = request.map(|r| (r.path, r.target, named_outcome.answerer()));
        shell.open_at_start(ctx, restored, named);
        up.came_up();
        shell
    };
    let mut app = eframe::create_native(
        "noido",
        native_options(),
        Box::new(move |cc| Ok(Box::new(create(&cc.egui_ctx)))),
        &event_loop,
    );
    event_loop.run_app(&mut app).map_err(no_window)?;
    outcome.result()
}

/// What a launch that handed `request` to the running app says, from its
/// answer; the running app is brought to the front.
#[cfg(target_os = "macos")]
fn handed_to_app(
    request: &instance::OpenRequest,
    answer: Option<instance::Answer>,
) -> Result<(), LaunchError> {
    use instance::Answer;
    let Some(answer) = answer else {
        return Err("the running noido did not answer".to_owned().into());
    };
    if let Answer::Opened { pid: Some(pid) } | Answer::Forward { pid: Some(pid) } = answer {
        noido_macos::activate_pid(pid);
    }
    let message = answered(&request.path, request.target.as_ref(), &answer);
    match answer {
        Answer::Opened { .. } | Answer::Forward { .. } => {
            eprintln!("{message}");
            Ok(())
        }
        // The app shows it in the file's window.
        Answer::Failed(_) => {
            eprintln!("noido: {message}");
            Err(LaunchError::Told)
        }
        // As it does this, for longer than a launch waits.
        Answer::Opening { .. } => {
            eprintln!("{message}");
            Err(LaunchError::Told)
        }
        Answer::Quitting => Err(message.into()),
    }
}

/// What a launch on macOS says about the running app's `answer` for
/// `path`; for a failure, the app's own message.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn answered(path: &Path, target: Option<&Target>, answer: &instance::Answer) -> String {
    use instance::Answer;
    let at = at(target);
    let path = path.display();
    match answer {
        Answer::Opened { .. } => format!("noido: opened {path}{at} in the running noido"),
        Answer::Opening { .. } => {
            format!("noido: {path} is still opening in the running noido")
        }
        Answer::Forward { .. } => {
            format!("noido: {path} is already open; brought its window forward{at}")
        }
        Answer::Failed(message) => message.clone(),
        Answer::Quitting => STILL_QUITTING.into(),
    }
}

/// Elsewhere: one process per document, handing over to the one that has
/// the file open.
#[cfg(not(target_os = "macos"))]
fn run(opening: Opening) -> Result<(), LaunchError> {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    use instance::{Activation, Claim};

    let Opening { path, target } = opening;
    // Created up front so that a later launch can wake the window while
    // this one is still starting.
    let ctx = egui::Context::default();
    let root = egui::ViewportId::ROOT;
    // Before reading the file: a launch on an open file only hands over,
    // and one on a file this launch is still reading is answered.
    // Held until the window closes, also while it says that the file can't
    // be opened: a later launch has it tried again there.
    let serving = match instance::claim(&path, target.as_ref(), document::shared_waker(&ctx, root))
    {
        Claim::Running => {
            eprintln!("{}", handed_over(&path, target.as_ref()));
            return Ok(());
        }
        Claim::First(serving) => Some(serving),
        Claim::Unavailable => None,
    };
    // This process shows a window: the scan can start.
    theme::warm_up_fonts();
    let shared = Arc::new(document::Shared::load());
    let feeds = shared.feeds();

    configure(&ctx);
    let theme_live = theme::Live::start(&ctx);
    let ending = Arc::default();
    interrupt::close_on_interrupt(ctx.clone(), Arc::clone(&ending));
    let name = shell::name_of(&path);
    #[allow(clippy::disallowed_methods, reason = "at launch, before the window")]
    let real = windows::Windows::<()>::canonical(&path);
    #[allow(clippy::disallowed_methods, reason = "at launch, before the window")]
    let frame = shared.store.as_ref().and_then(|s| s.frame_for(&real));
    let options = eframe::NativeOptions {
        viewport: crate::frame::window_builder(
            own_title_bar(
                egui::ViewportBuilder::default()
                    .with_title(format!("{name} — noido"))
                    // Ties the window to noido.desktop (`noido --install`).
                    .with_app_id("noido")
                    // GNOME on Wayland takes the desktop file's icon instead.
                    .with_icon(icon::window_icon()),
            ),
            frame,
        ),
        ..Default::default()
    };
    let activation = match &serving {
        Some(serving) => Activation::clone(serving),
        None => Activation::default(),
    };
    let pane = pane::Pane::opening(name, activation, None, frame);
    let open_doc: shell::OpenDoc = {
        let ctx = ctx.clone();
        Arc::new(move |path, real, target, viewport| {
            let app = document::open(path, real, target, &ctx, viewport, &shared)?;
            // Where the desktop keeps its own recent list, on Linux;
            // elsewhere noido has no list to note into.
            #[cfg(target_os = "linux")]
            let recents = desktop_recents::Recents::for_desktop();
            #[cfg(not(target_os = "linux"))]
            let recents: Option<desktop_recents::Recents> = None;
            // Here on the worker: it looks for every recent file.
            Ok(with_recent(
                app,
                shared.store.as_ref(),
                real,
                recents.as_ref(),
            ))
        })
    };
    let finish = Box::new(move |app: app::NoidoApp| app.with_theme(theme_live));
    let spawn = shell::on_a_thread();
    let single = single::Single::open(&ctx, path, target, pane, open_doc, spawn, finish)
        .with_ending(ending)
        .with_feeds(feeds);
    let failed = single.failed();
    eframe::run_native_ext(
        "noido",
        options,
        Some(ctx),
        Box::new(|_cc| Ok(Box::new(single))),
    )
    .map_err(no_window)?;
    if failed.load(Ordering::SeqCst) {
        return Err(LaunchError::Told);
    }
    Ok(())
}

/// `app` with the menu's recent files: `path`, a real path, noted as
/// opened now, and the ones opened before, from `store`; and, when there is
/// a desktop list, `path` noted there too.
#[cfg_attr(target_os = "macos", allow(dead_code))]
#[allow(
    clippy::disallowed_methods,
    reason = "on the worker that loads the document"
)]
fn with_recent(
    mut app: app::NoidoApp,
    store: Option<&Store>,
    path: &Path,
    recents: Option<&desktop_recents::Recents>,
) -> app::NoidoApp {
    if let Some(recents) = recents {
        if let Err(e) = recents.note(path) {
            eprintln!("noido: cannot save the desktop's recent files: {e}");
        }
        app.set_desktop_recents(recents.clone());
    }
    let Some(store) = store else {
        return app;
    };
    if let Err(e) = store.note_recent(path) {
        eprintln!("noido: cannot save the recent files: {e}");
    }
    app.set_recent(store.load_recent());
    app
}

/// What a launch on an already open file prints. The running noido answered,
/// but whether its window gets focus is up to the window manager.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn handed_over(path: &Path, target: Option<&Target>) -> String {
    let at = at(target);
    format!(
        "noido: {} is already open; asked its window to come forward{at}",
        path.display()
    )
}

/// Where a launch asked to go, as the end of a message.
fn at(target: Option<&Target>) -> String {
    match target {
        Some(Target::Page(page)) => format!(" at page {}", page + 1),
        Some(Target::Named(name)) => format!(" at {name:?}"),
        // The page is where it was once, and may not be where it opens.
        Some(Target::Text { .. }) => " at a place in the text".to_owned(),
        None => String::new(),
    }
}

/// noido draws its own title bar: on macOS under the system's transparent
/// one, which keeps its window buttons; elsewhere without the system frame.
fn own_title_bar(builder: egui::ViewportBuilder) -> egui::ViewportBuilder {
    if cfg!(target_os = "macos") {
        builder
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false)
            .with_titlebar_buttons_shown(true)
    } else {
        builder.with_decorations(false)
    }
}

/// The window's options, the hidden root's included.
#[cfg(target_os = "macos")]
fn native_options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: root_viewport(),
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            // Three drawables, not eframe's low-latency two. In fullscreen
            // macOS hands a layer's frames straight to the display, and with
            // two drawables `nextDrawable` waits three refreshes at a time:
            // a page scrolled in fullscreen at 20 fps where it scrolls at 60.
            // The frame of latency more is not felt in a reader.
            surface: eframe::egui_wgpu::SurfaceConfig::HIGH_THROUGHPUT,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// The root viewport, which holds the app and is never shown; see
/// `Shell`.
#[cfg(target_os = "macos")]
fn root_viewport() -> egui::ViewportBuilder {
    egui::ViewportBuilder::default()
        .with_title("noido")
        // eframe gives the Dock the root's icon, or its own if there is none;
        // it replaces the bundle's, so it has the bundle's margin.
        .with_icon(icon::app_icon_macos())
        .with_visible(false)
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    /// macOS in fullscreen hands a layer's frames to the display directly,
    /// and eframe's low-latency two drawables starve there: a page scrolled
    /// at 20 fps rather than 60. A Metal layer takes its frame latency plus
    /// one drawables, and the display wants three.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_window_asks_for_three_drawables() {
        let latency = native_options()
            .wgpu_options
            .surface
            .desired_maximum_frame_latency;
        assert_eq!(latency, Some(2), "latency + 1 drawables");
    }

    #[test]
    fn a_launch_offers_its_document_and_the_files_before_it() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let (a, b) = (dir.path().join("a.pdf"), dir.path().join("b.pdf"));
        for path in [&a, &b] {
            std::fs::write(path, b"pdf").unwrap();
        }
        let canonical = |path: &Path| std::fs::canonicalize(path).unwrap();
        store.note_recent(&canonical(&a)).unwrap();
        let app = with_recent(app::tests::blank_app(), Some(&store), &canonical(&b), None);
        assert_eq!(
            app::tests::recent_of(&app),
            [canonical(&b), canonical(&a)].as_slice()
        );
    }

    #[test]
    fn a_launch_notes_the_desktop_list() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::at(dir.path());
        let file = dir.path().join("a.pdf");
        std::fs::write(&file, b"pdf").unwrap();
        let list = dir.path().join("recently-used.xbel");
        let recents = desktop_recents::Recents::at(&list);

        with_recent(app::tests::blank_app(), Some(&store), &file, Some(&recents));

        let text = std::fs::read_to_string(&list).unwrap();
        assert!(text.contains("name=\"noido\""), "{text}");
        assert!(text.contains("a.pdf"), "{text}");
    }

    #[test]
    fn a_launch_with_no_store_offers_no_recent_files() {
        let app = with_recent(app::tests::blank_app(), None, Path::new("/x.pdf"), None);
        assert!(app::tests::recent_of(&app).is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_hidden_root_carries_the_app_icon() {
        let root = root_viewport();
        assert_eq!(root.visible, Some(false));
        assert_eq!(root.icon.as_deref(), Some(&icon::app_icon_macos()));
    }

    #[test]
    fn version_is_the_package_version_and_the_commit() {
        let (version, commit) = env!("NOIDO_VERSION")
            .split_once('+')
            .expect("the version carries its commit after a +");
        assert_eq!(version, env!("CARGO_PKG_VERSION"));
        let known = commit == "unknown";
        assert!(
            known || (commit.len() == 8 && commit.chars().all(|c| c.is_ascii_hexdigit())),
            "{commit} is neither a shortened commit nor unknown"
        );
    }

    #[test]
    fn the_parser_shows_the_stamped_version() {
        assert_eq!(
            Args::command().get_version(),
            Some(env!("NOIDO_VERSION")),
            "--version shows what the build script stamped"
        );
    }

    #[test]
    fn help_names_what_noido_opens() {
        let help = Args::command().render_help().to_string();
        let help = help.split_whitespace().collect::<Vec<_>>().join(" ");
        for wanted in [
            "Reader and note taker for PDFs, comics, EPUB and markdown",
            "PDF, CBZ, EPUB, markdown or text file, or a file: or noido: link, to open",
            "Add noido to the desktop's apps, so the file manager offers it",
        ] {
            assert!(help.contains(wanted), "missing {wanted:?} in {help}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn app_bundle_takes_a_dir_and_nothing_else() {
        let a = Args::try_parse_from(["noido", "--app-bundle", "out"]).unwrap();
        assert_eq!(a.app_bundle, Some(PathBuf::from("out")));
        for other in [
            &["a.pdf"][..],
            &["--page", "3"],
            &["--install"],
            &["--uninstall"],
            &["--foreground"],
        ] {
            let args = [&["noido", "--app-bundle", "out"], other].concat();
            let e = Args::try_parse_from(args).err().expect("a conflict");
            assert_eq!(
                e.kind(),
                clap::error::ErrorKind::ArgumentConflict,
                "{other:?}"
            );
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn app_bundle_is_unknown_off_macos() {
        let e = Args::try_parse_from(["noido", "--app-bundle", "out"]).err();
        assert_eq!(
            e.map(|e| e.kind()),
            Some(clap::error::ErrorKind::UnknownArgument)
        );
    }

    #[test]
    fn install_and_uninstall_take_no_file() {
        let install = Args::try_parse_from(["noido", "--install"]).unwrap();
        assert!(install.install && install.path.is_none());
        let uninstall = Args::try_parse_from(["noido", "--uninstall"]).unwrap();
        assert!(uninstall.uninstall && uninstall.path.is_none());
    }

    #[test]
    fn a_file_is_required_otherwise() {
        assert!(Args::try_parse_from(["noido"]).is_err());
        let open = Args::try_parse_from(["noido", "a.pdf"]).unwrap();
        assert_eq!(open.path, Some(OsString::from("a.pdf")));
    }

    #[test]
    fn yes_goes_with_install_and_uninstall() {
        for flag in ["-y", "--yes"] {
            let install = Args::try_parse_from(["noido", "--install", flag]).unwrap();
            assert!(install.install && install.yes, "{flag}");
            let uninstall = Args::try_parse_from(["noido", "--uninstall", flag]).unwrap();
            assert!(uninstall.uninstall && uninstall.yes, "{flag}");
        }
        assert!(!Args::try_parse_from(["noido", "--install"]).unwrap().yes);
    }

    #[test]
    fn yes_alone_is_an_error() {
        assert!(Args::try_parse_from(["noido", "-y"]).is_err());
        assert!(Args::try_parse_from(["noido", "-y", "a.pdf"]).is_err());
        // --app-bundle satisfies the file rule, so only `requires` rejects it.
        #[cfg(target_os = "macos")]
        assert!(Args::try_parse_from(["noido", "--app-bundle", "out", "-y"]).is_err());
    }

    #[test]
    fn install_flags_conflict_with_a_file_and_each_other() {
        assert!(Args::try_parse_from(["noido", "--install", "a.pdf"]).is_err());
        assert!(Args::try_parse_from(["noido", "--uninstall", "a.pdf"]).is_err());
        assert!(Args::try_parse_from(["noido", "--install", "--uninstall"]).is_err());
    }

    #[test]
    fn a_launch_that_could_not_open_its_document_is_shown_too() {
        let mut shown = Vec::new();
        let result = show_failure(Err("a.pdf: no such file".to_owned().into()), |message| {
            shown.push(message.to_owned());
        });
        assert_eq!(
            result,
            Err(LaunchError::Untold("a.pdf: no such file".to_owned()))
        );
        assert_eq!(shown, ["a.pdf: no such file"]);
    }

    #[test]
    fn a_failure_already_told_is_only_the_exit_status() {
        let result = show_failure(Err(LaunchError::Told), |message| panic!("showed {message}"));
        assert_eq!(result, Err(LaunchError::Told));
        assert_eq!(exit_code(result), ExitCode::FAILURE);
    }

    #[test]
    fn a_noido_without_a_window_does_not_try_another() {
        let no_window = || Err(no_window("no display"));
        let result = show_failure(no_window(), |message| panic!("showed {message}"));
        assert_eq!(result, no_window());
        assert_eq!(exit_code(result), ExitCode::FAILURE);
    }

    #[cfg(target_os = "macos")]
    fn handed(answer: Option<instance::Answer>) -> Result<(), LaunchError> {
        let request = instance::OpenRequest {
            path: PathBuf::from("a.pdf"),
            target: None,
        };
        handed_to_app(&request, answer)
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_failure_the_app_has_shown_is_not_shown_again() {
        let answer = instance::Answer::Failed("a.pdf: no such file".to_owned());
        assert_eq!(handed(Some(answer)), Err(LaunchError::Told));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_still_opening_after_the_wait_gets_no_window_beside_its_own() {
        let answer = instance::Answer::Opening { pid: None };
        assert_eq!(handed(Some(answer)), Err(LaunchError::Told));
    }

    /// It never listened, or was never asked: nothing of its own is up.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_that_says_nothing_at_all_is_shown() {
        assert_eq!(
            handed(None),
            Err(LaunchError::Untold(
                "the running noido did not answer".to_owned()
            ))
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_still_quitting_is_shown() {
        assert_eq!(
            handed(Some(instance::Answer::Quitting)),
            Err(LaunchError::Untold(STILL_QUITTING.to_owned()))
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_that_never_came_up_had_no_window() {
        // eframe ends its loop then, and keeps the reason to itself.
        let outcome = Outcome::default();
        let result = outcome.result();
        assert!(
            matches!(&result, Err(LaunchError::NoWindow(why)) if why.starts_with("cannot open window: ")),
            "{result:?}"
        );
        outcome.clone().came_up();
        assert_eq!(outcome.result(), Ok(()));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_named_file_that_fails_fails_the_launch() {
        use instance::Answer;
        let outcome = Outcome::default();
        outcome.came_up();
        outcome.answerer()(Answer::Opened { pid: None });
        assert_eq!(outcome.result(), Ok(()));
        outcome.answerer()(Answer::Quitting);
        assert_eq!(outcome.result(), Ok(()));
        outcome.answerer()(Answer::Failed("a.pdf: no such file".to_owned()));
        assert_eq!(outcome.result(), Err(LaunchError::Told));
    }

    #[test]
    fn a_launch_that_worked_shows_nothing() {
        let result = show_failure(Ok(()), |message| panic!("showed {message}"));
        assert_eq!(result, Ok(()));
    }

    #[test]
    fn handover_message_names_the_file() {
        assert_eq!(
            handed_over(Path::new("papers/a.pdf"), None),
            "noido: papers/a.pdf is already open; asked its window to come forward"
        );
    }

    #[test]
    fn handover_message_names_the_target() {
        assert_eq!(
            handed_over(Path::new("a.pdf"), Some(&Target::Page(50))),
            "noido: a.pdf is already open; asked its window to come forward at page 51"
        );
        assert_eq!(
            handed_over(Path::new("a.pdf"), Some(&Target::Named("x".into()))),
            "noido: a.pdf is already open; asked its window to come forward at \"x\""
        );
        // Its page may be another there.
        let at = noido_core::Location { part: 7, char: 1 };
        assert_eq!(
            handed_over(Path::new("a.epub"), Some(&Target::Text { page: 50, at })),
            "noido: a.epub is already open; asked its window to come forward at a place in the text"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn foreground_takes_a_file_or_none_on_macos() {
        let none = Args::try_parse_from(["noido", "--foreground"]).unwrap();
        assert!(none.foreground && none.path.is_none());
        let file = Args::try_parse_from(["noido", "--foreground", "a.pdf"]).unwrap();
        assert!(file.foreground);
        assert_eq!(file.path, Some(OsString::from("a.pdf")));
        assert!(!Args::try_parse_from(["noido", "a.pdf"]).unwrap().foreground);
        assert!(Args::try_parse_from(["noido", "--foreground", "--install"]).is_err());
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn foreground_is_accepted_on_linux() {
        let file = Args::try_parse_from(["noido", "--foreground", "a.pdf"]).unwrap();
        assert!(file.foreground);
        assert_eq!(file.path, Some(OsString::from("a.pdf")));
    }

    #[test]
    fn answer_messages_name_the_file_and_target() {
        use instance::Answer;
        let path = Path::new("papers/a.pdf");
        let page = Some(&Target::Page(50));
        assert_eq!(
            answered(path, page, &Answer::Opened { pid: None }),
            "noido: opened papers/a.pdf at page 51 in the running noido"
        );
        assert_eq!(
            answered(path, None, &Answer::Opened { pid: Some(7) }),
            "noido: opened papers/a.pdf in the running noido"
        );
        assert_eq!(
            answered(path, page, &Answer::Forward { pid: Some(7) }),
            "noido: papers/a.pdf is already open; brought its window forward at page 51"
        );
        assert_eq!(
            answered(
                path,
                None,
                &Answer::Failed("cannot read papers/a.pdf".into())
            ),
            "cannot read papers/a.pdf"
        );
        assert_eq!(
            answered(path, page, &Answer::Quitting),
            "noido is still quitting; try again"
        );
    }

    fn opening_of(args: &[&str]) -> Opening {
        opening(&Args::try_parse_from(args).unwrap()).unwrap()
    }

    #[test]
    fn page_flag() {
        assert_eq!(
            opening_of(&["noido", "a.pdf", "--page", "3"]),
            Opening {
                path: PathBuf::from("a.pdf"),
                target: Some(Target::Page(2)),
            }
        );
    }

    #[test]
    fn a_link_is_read() {
        assert_eq!(
            opening_of(&["noido", "noido:///b/a%20b.pdf#page=9"]),
            Opening {
                path: PathBuf::from("/b/a b.pdf"),
                target: Some(Target::Page(8)),
            }
        );
    }

    #[test]
    fn page_flag_wins_over_the_link() {
        assert_eq!(
            opening_of(&["noido", "noido:///b/a.pdf#page=9", "--page", "3"]).target,
            Some(Target::Page(2))
        );
    }

    #[test]
    fn page_zero_is_rejected() {
        assert!(Args::try_parse_from(["noido", "a.pdf", "--page", "0"]).is_err());
    }

    #[test]
    fn page_conflicts_with_install() {
        assert!(Args::try_parse_from(["noido", "--install", "--page", "3"]).is_err());
        assert!(Args::try_parse_from(["noido", "--uninstall", "--page", "3"]).is_err());
    }

    #[test]
    fn psn_arguments_are_dropped() {
        let args = without_psn(["noido", "-psn_0_12345", "a.pdf"].map(OsString::from));
        assert_eq!(args, ["noido", "a.pdf"].map(OsString::from));
    }

    #[test]
    fn finder_launch_is_no_argument_inside_a_bundle() {
        let bundled = Path::new("/A/noido.app/Contents/MacOS/noido");
        let bare = Path::new("/opt/homebrew/bin/noido");
        let none = [OsString::from("noido")];
        let one = ["noido", "a.pdf"].map(OsString::from);
        assert!(is_finder_launch(&none, bundled));
        assert!(!is_finder_launch(&none, bare));
        assert!(!is_finder_launch(&one, bundled));
    }

    #[test]
    fn file_urls_from_finder_are_read_exactly() {
        assert_eq!(
            opening_of(&["noido", "file:///b/a%20b%20%C3%A9%23.pdf"]).path,
            PathBuf::from("/b/a b é#.pdf")
        );
    }

    /// The started app's exit `code`, as `try_wait` gives it.
    #[cfg(target_os = "macos")]
    fn exit(code: i32) -> std::process::ExitStatus {
        std::os::unix::process::ExitStatusExt::from_raw(code << 8)
    }

    /// A launch in these tests answers on the first poll, so the wait is
    /// never reached: it keeps a hang from lasting forever.
    #[cfg(target_os = "macos")]
    const LAUNCH_WAIT: Duration = Duration::from_secs(30);

    /// A listener of its own, as a claim gets once no app runs.
    #[cfg(target_os = "macos")]
    fn first_claim() -> instance::AppClaim {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        instance::claim_app_at(&address, LAUNCH_WAIT, LAUNCH_WAIT, None, &|_| {})
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_launch_asks_again_until_the_quitting_app_is_gone() {
        use instance::AppClaim;
        let mut claims = 0;
        let claim = outwait_quit(
            || {
                claims += 1;
                match claims {
                    1 | 2 => AppClaim::Quitting,
                    _ => first_claim(),
                }
            },
            std::time::Instant::now,
            LAUNCH_WAIT,
            Duration::ZERO,
        );
        assert!(matches!(claim, AppClaim::First(_)));
        assert_eq!(claims, 3);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_launch_gives_up_on_an_app_that_goes_on_quitting() {
        use instance::AppClaim;
        // Each claim takes a second by this clock, the first one an hour:
        // the app was loading the file when it quit.
        let start = std::time::Instant::now();
        let seconds = std::cell::Cell::new(3600);
        let mut claims = 0;
        let claim = outwait_quit(
            || {
                claims += 1;
                seconds.set(seconds.get() + 1);
                AppClaim::Quitting
            },
            || start + Duration::from_secs(seconds.get()),
            Duration::from_secs(3),
            Duration::ZERO,
        );
        assert!(matches!(claim, AppClaim::Quitting));
        assert_eq!(claims, 4, "the first, and three seconds of others");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_started_app_that_lost_a_race_hands_over_to_the_winner() {
        use instance::Answer;
        // The started app found another one, started by a launch at the
        // same moment, and quit well; that one listens by now.
        let mut sends = 0;
        let answer = await_app(
            || {
                sends += 1;
                (sends > 1).then_some(Answer::Opened { pid: Some(7) })
            },
            || Some(Ended::Exited(exit(0))),
            LAUNCH_WAIT,
            Duration::ZERO,
        );
        assert_eq!(answer, Ok(Some(Answer::Opened { pid: Some(7) })));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_started_app_that_quit_with_nobody_listening_is_a_failure() {
        for code in [0, 1] {
            let answer = await_app(
                || None,
                || Some(Ended::Exited(exit(code))),
                LAUNCH_WAIT,
                Duration::ZERO,
            );
            assert!(
                matches!(&answer, Err(e) if e.contains("quit at once")),
                "{code}: {answer:?}"
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_macos_does_not_start_fails_the_launch_with_the_reason() {
        let answer = await_app(
            || None,
            || Some(Ended::NotStarted("it is damaged".to_owned())),
            LAUNCH_WAIT,
            Duration::ZERO,
        );
        assert_eq!(answer, Err("cannot start noido: it is damaged".to_owned()));
    }

    /// As above: another launch may have started one that listens by now.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_macos_does_not_start_may_have_another_listening() {
        use instance::Answer;
        let mut sends = 0;
        let answer = await_app(
            || {
                sends += 1;
                (sends > 1).then_some(Answer::Opened { pid: Some(7) })
            },
            || Some(Ended::NotStarted("it is damaged".to_owned())),
            LAUNCH_WAIT,
            Duration::ZERO,
        );
        assert_eq!(answer, Ok(Some(Answer::Opened { pid: Some(7) })));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_started_app_that_fails_is_not_asked_again() {
        let mut sends = 0;
        let answer = await_app(
            || {
                sends += 1;
                None
            },
            || Some(Ended::Exited(exit(1))),
            LAUNCH_WAIT,
            Duration::ZERO,
        );
        assert!(answer.is_err());
        assert_eq!(sends, 1);
    }
}
