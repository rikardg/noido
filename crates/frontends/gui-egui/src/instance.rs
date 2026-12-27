//! Handing a launch over to the noido already running, through local
//! sockets. On macOS one app per executable listens on a socket named
//! after the executable's path: a later launch hands it the file to open,
//! with the page or place to go to, hears how it went, and exits.
//! Elsewhere it is one window per file: a running noido listens on a
//! socket named after its file's path, and a later launch on the same
//! file hands over to it and exits.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
use interprocess::local_socket::GenericFilePath;
#[cfg(windows)]
use interprocess::local_socket::GenericNamespaced;
use interprocess::local_socket::{ListenerOptions, Name, Stream, prelude::*};
use noido_core::{Target, parse_fragment, to_fragment};

use crate::watch::Waker;

/// The longest request line read, in bytes.
#[cfg_attr(target_os = "macos", allow(dead_code))]
const MAX_REQUEST: usize = 512;

/// How long a launch waits for the running noido to answer.
const TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 30 } else { 1 });

/// What a launch sends, then a space and the target's fragment if it has
/// one (`activate page=52`); and what the running noido answers.
const ACTIVATE: &str = "activate";
const OK: &str = "ok";

/// Where a document's socket is: a socket file on Unix, a named pipe on
/// Windows.
#[cfg(unix)]
type Address = PathBuf;
#[cfg(windows)]
type Address = String;

/// The outcome of asking whether the file is open already.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub enum Claim {
    /// It is, and that noido was asked to come forward: this launch is done.
    Running,
    /// It isn't; this launch answers later ones from now on, while it is
    /// still reading the file, until the claim is dropped.
    First(Serving),
    /// No socket could be had: open the file without listening.
    Unavailable,
}

/// A file claimed by this launch, answered on a thread of its own. What
/// later launches ask is in the [`Activation`] it derefs to. Dropped, it
/// answers no more and removes its socket file, so later launches open
/// their own window.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub struct Serving {
    activation: Activation,
    closed: Arc<AtomicBool>,
    /// Read on Unix only, to remove the socket file.
    #[cfg_attr(windows, allow(dead_code))]
    address: Address,
}

impl std::ops::Deref for Serving {
    type Target = Activation;

    fn deref(&self) -> &Activation {
        &self.activation
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        // Named pipes go with the process.
        #[cfg(unix)]
        #[allow(clippy::disallowed_methods, reason = "once the window is closed")]
        let _ = std::fs::remove_file(&self.address);
    }
}

/// What a later launch asked of the window.
#[derive(Debug, PartialEq)]
pub struct Request {
    /// Where to go, besides coming forward.
    pub target: Option<Target>,
}

/// Set when a later launch asked the window to come forward.
#[derive(Clone, Default)]
pub struct Activation(Arc<Mutex<Option<Request>>>);

impl Activation {
    /// What was asked since the last call, if anything.
    pub fn take(&self) -> Option<Request> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// Asks the window to come forward, and to go to `target`. A request
    /// without a target keeps the one still waiting.
    pub(crate) fn request(&self, target: Option<Target>) {
        let mut waiting = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let target = target.or_else(|| waiting.take().and_then(|r| r.target));
        *waiting = Some(Request { target });
    }
}

/// Hands over to the noido that has `path` open, if there is one, asking it
/// to go to `target`; otherwise claims the file for this launch. Doesn't
/// read the file. Elsewhere than on macOS, where the app claims one
/// socket for all its files.
///
/// `waker` is called when a later launch asks the window to come forward.
#[cfg_attr(target_os = "macos", allow(dead_code))]
#[allow(clippy::disallowed_methods, reason = "at launch, before the window")]
pub fn claim(path: &Path, target: Option<&Target>, waker: Waker) -> Claim {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    match address(&canonical) {
        Some(address) => claim_at(&address, TIMEOUT, target, waker),
        None => Claim::Unavailable,
    }
}

/// [`claim`] for the socket at `address`, waiting up to `timeout` for an
/// answer.
fn claim_at(address: &Address, timeout: Duration, target: Option<&Target>, waker: Waker) -> Claim {
    let Ok(name) = to_name(address) else {
        return Claim::Unavailable;
    };
    if let Ok(stream) = Stream::connect(name.clone()) {
        // A noido that doesn't answer can't be displaced either.
        return match hand_over(stream, timeout, target) {
            Some(_) => Claim::Running,
            None => Claim::Unavailable,
        };
    }
    match bind(name, timeout) {
        Some(listener) => {
            let closed = Arc::new(AtomicBool::new(false));
            Claim::First(Serving {
                activation: serve(listener, waker, closed.clone()),
                closed,
                address: address.clone(),
            })
        }
        None => Claim::Unavailable,
    }
}

/// Listens at `name`, replacing a socket file left by a crash: callers
/// have found nobody answering there.
fn bind(name: Name<'_>, timeout: Duration) -> Option<interprocess::local_socket::Listener> {
    ListenerOptions::new()
        .name(name)
        .try_overwrite(true)
        .max_spin_time(timeout)
        .create_sync()
        .ok()
}

/// How an exchange with a running noido ended.
enum Asked<T> {
    Answered(T),
    /// The connection closed first: that noido is ending, or has.
    Closed,
    /// It said nothing in time, or nothing that can be read.
    Unanswered,
}

/// Writes `request` as a line to `stream` and reads the answer lines,
/// which `parse` reads, up to the one that is the `last`, waiting for it
/// up to `timeout`; without it, the one before stands. The exchange runs
/// on a thread of its own, since named pipes on Windows have no read
/// timeout. A peer that never answers leaves the thread waiting until this
/// launch exits, moments later.
fn ask<T: Send + 'static>(
    stream: Stream,
    request: String,
    timeout: Duration,
    parse: fn(&str) -> Option<T>,
    mut last: impl FnMut(&T) -> bool,
) -> Asked<T> {
    let (answered_tx, answered) = mpsc::channel();
    let exchange = move || {
        let mut reader = BufReader::new(stream);
        let mut sent = writeln!(reader.get_mut(), "{request}");
        loop {
            let mut line = String::new();
            let answer = match sent.and_then(|()| reader.read_line(&mut line)) {
                Ok(0) | Err(_) => Asked::Closed,
                Ok(_) => match parse(line.trim_end()) {
                    Some(answer) => Asked::Answered(answer),
                    None => Asked::Unanswered,
                },
            };
            let more = matches!(answer, Asked::Answered(_));
            // Nobody listens any more once the last answer is in.
            if answered_tx.send(answer).is_err() || !more {
                return;
            }
            sent = Ok(());
        }
    };
    // Without the thread, the channel closes at once: unanswered.
    let _ = thread::Builder::new()
        .name("noido-hand-over".into())
        .spawn(exchange);
    let start = Instant::now();
    let mut so_far = Asked::Unanswered;
    loop {
        let left = timeout.saturating_sub(start.elapsed());
        match answered.recv_timeout(left) {
            Ok(Asked::Answered(answer)) if !last(&answer) => so_far = Asked::Answered(answer),
            Ok(ended) => return ended,
            Err(_) => return so_far,
        }
    }
}

/// Accepts connections on `listener` on a thread of its own, handing each
/// to `handle` on a thread of its own, so one that never asks holds up
/// nobody else.
fn accept_loop(
    listener: interprocess::local_socket::Listener,
    name: &'static str,
    handle: impl Fn(Stream) + Clone + Send + 'static,
) {
    // Without the thread, later launches time out and open their own window.
    let _ = thread::Builder::new().name(name.into()).spawn(move || {
        for stream in listener.incoming().filter_map(Result::ok) {
            let handle = handle.clone();
            let _ = thread::Builder::new()
                .name("noido-answer".into())
                .spawn(move || handle(stream));
        }
    });
}

/// Reads one whole request line of at most `max` bytes from `stream`,
/// without its line end; the stream back with it, to answer on. A client
/// can't make the line grow without end.
fn read_request(stream: Stream, max: usize) -> Option<(String, Stream)> {
    // Unsupported on Windows; there a silent launch keeps only its own
    // thread waiting.
    let _ = stream.set_recv_timeout(Some(TIMEOUT));
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let read = (&mut reader).take(max as u64).read_line(&mut line);
    if read.is_err() || !line.ends_with('\n') {
        return None;
    }
    line.truncate(line.trim_end_matches(['\r', '\n']).len());
    Some((line, reader.into_inner()))
}

/// Asks the noido at the other end of `stream` to come forward and go to
/// `target`; `None` if it doesn't answer within `timeout`.
fn hand_over(stream: Stream, timeout: Duration, target: Option<&Target>) -> Option<()> {
    let request = match target {
        Some(target) => format!("{ACTIVATE} {}", to_fragment(target)),
        None => ACTIVATE.to_owned(),
    };
    match ask(stream, request, timeout, parse_answer, |()| true) {
        Asked::Answered(()) => Some(()),
        Asked::Closed | Asked::Unanswered => None,
    }
}

/// Whether `line` is an answer: `ok`, or `ok 123` from the versions that
/// sent their pid, which nothing reads.
fn parse_answer(line: &str) -> Option<()> {
    match line.strip_prefix(OK)? {
        "" => Some(()),
        rest => rest.strip_prefix(' ')?.parse::<u32>().ok().map(|_| ()),
    }
}

/// Answers later launches at `listener` on a thread of its own, until
/// `closed` is set; `waker` is called when one asks the window to come
/// forward.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn serve(
    listener: interprocess::local_socket::Listener,
    waker: Waker,
    closed: Arc<AtomicBool>,
) -> Activation {
    let activation = Activation::default();
    let requested = activation.clone();
    accept_loop(listener, "noido-instance", move |stream| {
        if closed.load(Ordering::SeqCst) {
            return;
        }
        answer(stream, |target| {
            requested.request(target);
            waker();
        });
    });
    activation
}

/// Reads one request from `stream`; on "activate" calls `activate` with
/// the target it names, then answers.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn answer(stream: Stream, activate: impl FnOnce(Option<Target>)) {
    let Some((line, mut stream)) = read_request(stream, MAX_REQUEST) else {
        return;
    };
    let line = line.trim_end();
    let target = match line.strip_prefix(ACTIVATE) {
        Some("") => None,
        Some(rest) if rest.starts_with(' ') => parse_fragment(&rest[1..]),
        _ => return,
    };
    activate(target);
    // A bare "ok": older senders accept nothing else.
    let _ = writeln!(stream, "{OK}");
}

// One socket per executable: the macOS shell listens on it, and launches
// from a terminal hand their files to it.

/// The longest app request line read, in bytes.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MAX_APP_REQUEST: usize = 4096;

/// How long a sender waits for the answer: a large file loads first.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

/// What a quitting app answers.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const QUITTING: &str = "quitting";

/// A request to open a file, with the place to go to.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenRequest {
    pub path: PathBuf,
    pub target: Option<Target>,
}

/// What the app answers: once it has tried the file, or when it quits.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// The file's window is up and its document is loading; another answer
    /// follows. `pid` is the app's process.
    Opening { pid: Option<u32> },
    /// A new window was opened; `pid` is the app's process.
    Opened { pid: Option<u32> },
    /// The file was open already, and its window was brought forward.
    Forward { pid: Option<u32> },
    /// The file could not be opened.
    Failed(String),
    /// The app is quitting, and did not open the file.
    Quitting,
}

/// The outcome of asking whether this executable's app runs already.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum AppClaim {
    /// It does. `None`: it answered nothing in time.
    Running(Option<Answer>),
    /// It does, but not for long: it is quitting, or it closed the
    /// connection without an answer, as a process that ends does.
    Quitting,
    /// It doesn't; this launch listens for later ones.
    First(AppListener),
    /// No socket could be had.
    Unavailable,
}

/// The socket of the app of an executable.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct AppListener(interprocess::local_socket::Listener);

/// The way to answer one request; dropped, it closes the connection, and
/// a sender without its answer sees none.
pub struct Reply(Stream);

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reply")
    }
}

impl Reply {
    /// Answers with `outcome`; its pid, if any, is this process.
    pub fn send(&mut self, outcome: Answer) {
        let pid = std::process::id();
        let line = match outcome {
            Answer::Opening { .. } => format!("opening {pid}"),
            Answer::Opened { .. } => format!("opened {pid}"),
            Answer::Forward { .. } => format!("forward {pid}"),
            Answer::Failed(message) => format!("failed {}", one_line(&message)),
            Answer::Quitting => QUITTING.to_owned(),
        };
        let _ = writeln!(self.0, "{line}");
    }
}

/// `text` on one line.
fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}

/// What has arrived at an [`AppListener`] since it was last asked.
#[derive(Clone, Default)]
pub struct AppRequests(Arc<Mutex<Arrived>>);

/// Both under one lock, so a request is either there for the quit to
/// answer or finds the app quitting.
#[derive(Default)]
struct Arrived {
    waiting: Vec<(OpenRequest, Reply)>,
    quitting: bool,
}

impl AppRequests {
    /// Everything that arrived since the last call, oldest first.
    pub fn take(&self) -> Vec<(OpenRequest, Reply)> {
        std::mem::take(&mut self.lock().waiting)
    }

    /// Says that the app is quitting: to every request waiting, and from
    /// now on to each as it arrives.
    pub fn quit(&self) {
        let waiting = {
            let mut arrived = self.lock();
            arrived.quitting = true;
            std::mem::take(&mut arrived.waiting)
        };
        for (_, mut reply) in waiting {
            reply.send(Answer::Quitting);
        }
    }

    /// The app goes on after all, and takes requests again.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn stay(&self) {
        self.lock().quitting = false;
    }

    /// Whether requests are turned away.
    #[cfg(test)]
    pub fn is_quitting(&self) -> bool {
        self.lock().quitting
    }

    /// Adds a request for the app to take, unless it is quitting: then the
    /// request is answered here. Whether it was added.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn add(&self, request: OpenRequest, mut reply: Reply) -> bool {
        let mut arrived = self.lock();
        if arrived.quitting {
            drop(arrived);
            reply.send(Answer::Quitting);
            return false;
        }
        arrived.waiting.push((request, reply));
        true
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Arrived> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The request line for `request`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn app_request_line(request: &OpenRequest) -> String {
    let fragment = request.target.as_ref().map_or("-".to_owned(), to_fragment);
    format!("open {fragment} {}", request.path.to_string_lossy())
}

/// What a request line asks, if it is one.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_app_request(line: &str) -> Option<OpenRequest> {
    let rest = line.strip_prefix("open ")?;
    let (fragment, path) = rest.split_once(' ')?;
    if path.is_empty() {
        return None;
    }
    let target = match fragment {
        "-" => None,
        fragment => Some(parse_fragment(fragment)?),
    };
    Some(OpenRequest {
        path: PathBuf::from(path),
        target,
    })
}

/// What an answer line says, if it is one. A bare `opened` or `forward`
/// names no pid.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_app_answer(line: &str) -> Option<Answer> {
    let pid = |rest: &str| match rest {
        "" => Some(None),
        rest => rest.strip_prefix(' ')?.parse().ok().map(Some),
    };
    if let Some(rest) = line.strip_prefix("opening") {
        return Some(Answer::Opening { pid: pid(rest)? });
    }
    if let Some(rest) = line.strip_prefix("opened") {
        return Some(Answer::Opened { pid: pid(rest)? });
    }
    if let Some(rest) = line.strip_prefix("forward") {
        return Some(Answer::Forward { pid: pid(rest)? });
    }
    if line == QUITTING {
        return Some(Answer::Quitting);
    }
    let message = line.strip_prefix("failed")?;
    match message {
        "" => Some(Answer::Failed(String::new())),
        message => Some(Answer::Failed(message.strip_prefix(' ')?.to_owned())),
    }
}

/// The socket of the app of `exe`: next to the per-file ones. Its name is
/// short: macOS allows socket paths of only 104 bytes, and the temporary
/// directory takes half of that.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn app_address(exe: &Path) -> Option<Address> {
    named_address(&app_name(exe))
}

/// The name of the app socket of `exe`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[allow(clippy::disallowed_methods, reason = "at launch, before the window")]
fn app_name(exe: &Path) -> String {
    let canonical = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    format!("app-{}", path_hash(&canonical))
}

/// Hands `request` to the app of `exe` if one runs, and waits for its
/// answer. With no `request` it only checks, answering `Running(None)` if
/// one runs, quitting or not. Otherwise this launch becomes the app's
/// listener. `opening` is called with the app's pid as soon as it has a
/// window up for the file; the answer then names none.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn claim_app(exe: &Path, request: Option<&OpenRequest>, opening: &dyn Fn(u32)) -> AppClaim {
    match app_address(exe) {
        Some(address) => claim_app_at(&address, TIMEOUT, ANSWER_TIMEOUT, request, opening),
        None => AppClaim::Unavailable,
    }
}

/// [`claim_app`] for the socket at `address`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn claim_app_at(
    address: &Address,
    timeout: Duration,
    answer_timeout: Duration,
    request: Option<&OpenRequest>,
    opening: &dyn Fn(u32),
) -> AppClaim {
    let Ok(name) = to_name(address) else {
        return AppClaim::Unavailable;
    };
    // From the connect through the bind, one launch at a time: `bind`
    // replaces a socket it finds, so two launches between them could each
    // become an app.
    // Released before the hand-over: the others need not wait for its
    // answer.
    let claimed = {
        let Some(_lock) = claim_lock(address, timeout) else {
            return AppClaim::Unavailable;
        };
        Stream::connect(name.clone()).map_err(|_| bind(name, timeout))
    };
    match claimed {
        Ok(stream) => match request.map(|r| exchange(stream, r, answer_timeout, opening)) {
            Some(Asked::Answered(Answer::Quitting) | Asked::Closed) => AppClaim::Quitting,
            Some(Asked::Answered(answer)) => AppClaim::Running(Some(answer)),
            Some(Asked::Unanswered) | None => AppClaim::Running(None),
        },
        Err(Some(listener)) => AppClaim::First(AppListener(listener)),
        Err(None) => AppClaim::Unavailable,
    }
}

/// An exclusive lock on a file beside the socket at `address`, waited for
/// up to `timeout`; released when dropped.
#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[allow(clippy::disallowed_methods, reason = "at launch, before the window")]
fn claim_lock(address: &Address, timeout: Duration) -> Option<std::fs::File> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(address.with_extension("lock"))
        .ok()?;
    let start = std::time::Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Some(file),
            Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < timeout => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(_) => return None,
        }
    }
}

/// Named pipes are created exclusively; nothing to lock.
#[cfg(windows)]
fn claim_lock(_address: &Address, _timeout: Duration) -> Option<()> {
    Some(())
}

/// Hands `request` to the app of `exe`, which must run already: never
/// binds. `None` when none listens, or none answers but to say that it is
/// quitting. `opening` is as for [`claim_app`].
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn send(exe: &Path, request: &OpenRequest, opening: &dyn Fn(u32)) -> Option<Answer> {
    send_at(&app_address(exe)?, request, ANSWER_TIMEOUT, opening)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn send_at(
    address: &Address,
    request: &OpenRequest,
    answer_timeout: Duration,
    opening: &dyn Fn(u32),
) -> Option<Answer> {
    let stream = Stream::connect(to_name(address).ok()?).ok()?;
    match exchange(stream, request, answer_timeout, opening) {
        Asked::Answered(Answer::Quitting) | Asked::Closed | Asked::Unanswered => None,
        Asked::Answered(answer) => Some(answer),
    }
}

/// Writes `request` to `stream` and reads the answer. One the app would
/// not read is not sent, so that it is not taken for an app that ends.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn exchange(
    stream: Stream,
    request: &OpenRequest,
    answer_timeout: Duration,
    opening: &dyn Fn(u32),
) -> Asked<Answer> {
    let line = app_request_line(request);
    if line.len() >= MAX_APP_REQUEST || line.contains(['\r', '\n']) {
        return Asked::Unanswered;
    }
    let mut told = false;
    let last = |answer: &Answer| {
        let Answer::Opening { pid } = answer else {
            return true;
        };
        if let Some(pid) = pid {
            opening(*pid);
            told = true;
        }
        false
    };
    match ask(stream, line, answer_timeout, parse_app_answer, last) {
        Asked::Answered(Answer::Opened { .. }) if told => {
            Asked::Answered(Answer::Opened { pid: None })
        }
        Asked::Answered(Answer::Forward { .. }) if told => {
            Asked::Answered(Answer::Forward { pid: None })
        }
        asked => asked,
    }
}

impl AppListener {
    /// Collects requests on a thread of its own, calling `waker` after
    /// each arrival. They are answered through their [`Reply`], or here
    /// once the app is quitting.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn serve(self, waker: Waker) -> AppRequests {
        let requests = AppRequests::default();
        let arrived = requests.clone();
        accept_loop(self.0, "noido-app", move |stream| {
            if let Some((request, reply)) = read_app_request(stream)
                && arrived.add(request, reply)
            {
                waker();
            }
        });
        requests
    }
}

/// Reads one request line from `stream`, within the limit.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn read_app_request(stream: Stream) -> Option<(OpenRequest, Reply)> {
    let (line, stream) = read_request(stream, MAX_APP_REQUEST)?;
    Some((parse_app_request(&line)?, Reply(stream)))
}

/// A short name for `canonical`, the same for every launch on it.
fn path_hash(canonical: &Path) -> String {
    let hash = blake3::hash(canonical.as_os_str().as_encoded_bytes());
    hash.to_hex()[..32].to_owned()
}

/// The socket file for `canonical`.
#[cfg(unix)]
fn address(canonical: &Path) -> Option<Address> {
    named_address(&path_hash(canonical))
}

/// The socket called `name`, in [`socket_dir`].
#[cfg(unix)]
fn named_address(name: &str) -> Option<Address> {
    Some(socket_dir()?.join(format!("{name}.sock")))
}

/// The directory the sockets are in, made if need be; looked for once
/// per run. `None` if there is none to use: hand-over is off then, and a
/// directory found unfit is named on stderr, once.
#[cfg(unix)]
fn socket_dir() -> Option<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        match socket_dir_in(runtime.as_deref(), &std::env::temp_dir()) {
            Ok(dir) => Some(dir),
            Err(NoDir::Refused(note)) => {
                eprintln!("{note}");
                None
            }
            Err(NoDir::Unavailable) => None,
        }
    })
    .clone()
}

/// Why there is no socket directory.
#[cfg(unix)]
#[derive(Debug, PartialEq)]
enum NoDir {
    /// It could not be made or looked at.
    Unavailable,
    /// One is there, but not fit to use: the note to print says which
    /// and why.
    Refused(String),
}

/// `noido` in the user's runtime directory `runtime` where there is one
/// (a relative one is invalid, and not taken), else [`fallback_dir`] in
/// the temporary directory `temp`; made 0700. One found there is used
/// only if it is a directory (not a link), the user's, and 0700: another
/// user could have made it to squat on the sockets, or to listen in.
/// Another user making `/tmp/noido-<uid>` first can so only turn
/// hand-over off. Nothing found is changed: an unfit one is refused, with
/// a note saying to delete it.
#[cfg(unix)]
#[allow(clippy::disallowed_methods, reason = "at launch, before the window")]
fn socket_dir_in(runtime: Option<&Path>, temp: &Path) -> Result<PathBuf, NoDir> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let runtime = runtime.filter(|runtime| runtime.is_absolute());
    let parent = runtime.unwrap_or(temp);
    // The user's id, as the owner of a file just made.
    let made = tempfile::tempfile_in(parent).map_err(|_| NoDir::Unavailable)?;
    let uid = made.metadata().map_err(|_| NoDir::Unavailable)?.uid();
    let dir = match runtime {
        Some(runtime) => runtime.join("noido"),
        None => fallback_dir(temp, uid, is_users_own(temp, uid)),
    };
    // The umask can only take bits away from 0700.
    if let Err(e) = std::fs::DirBuilder::new().mode(0o700).create(&dir)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(NoDir::Unavailable);
    }
    let meta = std::fs::symlink_metadata(&dir).map_err(|_| NoDir::Unavailable)?;
    let mode = meta.permissions().mode() & 0o777;
    let refusal = if meta.is_symlink() {
        Refusal::Link
    } else if !meta.is_dir() {
        Refusal::NotDir
    } else if meta.uid() != uid {
        Refusal::Owner(meta.uid())
    } else if mode != 0o700 {
        Refusal::Mode(mode)
    } else {
        return Ok(dir);
    };
    Err(NoDir::Refused(refusal.note(&dir)))
}

/// Why a socket directory found is not used.
#[cfg(unix)]
enum Refusal {
    Link,
    NotDir,
    /// Someone else's, by their uid.
    Owner(u32),
    /// The user's, but not 0700: its permission bits.
    Mode(u32),
}

#[cfg(unix)]
impl Refusal {
    /// The note on stderr for the directory `dir`, refused for this.
    fn note(&self, dir: &Path) -> String {
        let (reason, then) = match self {
            Refusal::Link => ("it is a link".to_owned(), "delete it to fix"),
            Refusal::NotDir => ("it is not a directory".to_owned(), "delete it to fix"),
            // In a shared /tmp the user cannot delete it.
            Refusal::Owner(uid) => (
                format!("it belongs to user {uid}"),
                "hand-over is off while it is there",
            ),
            Refusal::Mode(mode) => (
                format!("its mode is {mode:04o}, not 0700"),
                "delete it to fix",
            ),
        };
        format!(
            "noido: not using {} for single-instance hand-over: {reason}; {then}",
            dir.display()
        )
    }
}

/// The socket directory in the temporary directory `temp` for the user
/// `uid`: `noido-<uid>`, or just `noido` where `temp` is the user's own
/// (`per_user_temp`; macOS's $TMPDIR is). There the uid would only make
/// the socket paths longer, and an Active Directory uid of 10 digits
/// takes the app socket past macOS's 104 bytes.
#[cfg(unix)]
fn fallback_dir(temp: &Path, uid: u32, per_user_temp: bool) -> PathBuf {
    if per_user_temp {
        temp.join("noido")
    } else {
        temp.join(format!("noido-{uid}"))
    }
}

/// Whether the temporary directory `temp` is the user `uid`'s own: theirs,
/// and no one else can write to it. A shared one such as /tmp is not, nor
/// is a $TMPDIR pointed at one.
#[cfg(unix)]
#[allow(clippy::disallowed_methods, reason = "at launch, before the window")]
fn is_users_own(temp: &Path, uid: u32) -> bool {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    std::fs::metadata(temp)
        .is_ok_and(|meta| meta.uid() == uid && meta.permissions().mode() & 0o022 == 0)
}

/// A named pipe for `canonical`, per user: pipe names are machine-wide.
#[cfg(windows)]
fn address(canonical: &Path) -> Option<Address> {
    let user = std::env::var("USERNAME").unwrap_or_default();
    Some(format!("noido-{user}-{}", path_hash(canonical)))
}

/// The pipe called `name`, per user.
#[cfg(windows)]
fn named_address(name: &str) -> Option<Address> {
    let user = std::env::var("USERNAME").unwrap_or_default();
    Some(format!("noido-{name}-{user}"))
}

#[cfg(unix)]
fn to_name(address: &Address) -> std::io::Result<Name<'_>> {
    address.as_path().to_fs_name::<GenericFilePath>()
}

#[cfg(windows)]
fn to_name(address: &Address) -> std::io::Result<Name<'_>> {
    address.as_str().to_ns_name::<GenericNamespaced>()
}

#[cfg(all(test, unix))]
mod tests {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use interprocess::local_socket::{GenericFilePath, ListenerOptions, Stream};

    use noido_core::Target;

    use super::*;

    fn no_waker() -> Waker {
        Arc::new(|| {})
    }

    #[test]
    fn second_claim_hands_over() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let Claim::First(activation) = claim_at(&address, TIMEOUT, None, no_waker()) else {
            panic!("first claim");
        };
        assert!(activation.take().is_none());
        assert!(matches!(
            claim_at(&address, TIMEOUT, None, no_waker()),
            Claim::Running
        ));
        assert_eq!(activation.take(), Some(Request { target: None }));
        assert!(activation.take().is_none(), "taken twice");
    }

    #[test]
    fn a_claim_lets_go_when_dropped() {
        // A launch that couldn't open its file drops its claim before it
        // shows the error: a later launch must not be told it was handed
        // over to a window that isn't there.
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let Claim::First(serving) = claim_at(&address, TIMEOUT, None, no_waker()) else {
            panic!("first claim");
        };
        drop(serving);
        assert!(!address.exists(), "socket file left");
        assert!(matches!(
            claim_at(&address, TIMEOUT, None, no_waker()),
            Claim::First(_)
        ));
    }

    #[test]
    fn a_claim_answers_from_the_moment_it_is_made() {
        // No claim comes without its server, so a launch still reading its
        // file answers a second one, which would otherwise open a second
        // window.
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let Claim::First(activation) = claim_at(&address, TIMEOUT, None, no_waker()) else {
            panic!("first claim");
        };
        let page = Some(Target::Page(4));
        assert!(matches!(
            claim_at(&address, TIMEOUT, page.as_ref(), no_waker()),
            Claim::Running
        ));
        assert_eq!(activation.take(), Some(Request { target: page }));
    }

    #[test]
    fn the_answer_is_what_older_senders_expect() {
        // Senders before the pid was added accept exactly "ok"; anything
        // else and they open a second window.
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let Claim::First(_activation) = claim_at(&address, TIMEOUT, None, no_waker()) else {
            panic!("first claim");
        };
        let stream = Stream::connect(to_name(&address).unwrap()).unwrap();
        let mut reader = BufReader::new(stream);
        writeln!(reader.get_mut(), "activate page=3").unwrap();
        let mut answer = String::new();
        reader.read_line(&mut answer).unwrap();
        assert_eq!(answer, "ok\n");
    }

    #[test]
    fn a_bare_ok_still_counts_as_handed_over() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let name = address.as_path().to_fs_name::<GenericFilePath>().unwrap();
        let listener = ListenerOptions::new().name(name).create_sync().unwrap();
        let server = thread::spawn(move || {
            let stream = listener.incoming().next().unwrap().unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            writeln!(reader.get_mut(), "ok").unwrap();
        });
        assert!(matches!(
            claim_at(&address, TIMEOUT, None, no_waker()),
            Claim::Running
        ));
        server.join().unwrap();
    }

    #[test]
    fn answers_parse_leniently() {
        assert_eq!(parse_answer("ok"), Some(()));
        assert_eq!(parse_answer("ok 123"), Some(()));
        assert_eq!(parse_answer("ok x"), None);
        assert_eq!(parse_answer("ok 1 2"), None);
        assert_eq!(parse_answer("okay"), None);
        assert_eq!(parse_answer(""), None);
    }

    #[test]
    fn different_path_is_first() {
        let dir = tempfile::TempDir::new().unwrap();
        let Claim::First(_a) = claim_at(&dir.path().join("a.sock"), TIMEOUT, None, no_waker())
        else {
            panic!("a");
        };
        assert!(matches!(
            claim_at(&dir.path().join("b.sock"), TIMEOUT, None, no_waker()),
            Claim::First(_)
        ));
    }

    #[test]
    fn stale_socket_is_taken_over() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        std::fs::write(&address, "").unwrap();
        assert!(matches!(
            claim_at(&address, TIMEOUT, None, no_waker()),
            Claim::First(_)
        ));
    }

    #[test]
    fn silent_listener_times_out() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let name = address.as_path().to_fs_name::<GenericFilePath>().unwrap();
        // Never accepts, so a connection waits unanswered in its backlog.
        let _silent = ListenerOptions::new().name(name).create_sync().unwrap();
        let start = Instant::now();
        let claim = claim_at(&address, Duration::from_millis(200), None, no_waker());
        assert!(matches!(claim, Claim::Unavailable));
        let waited = start.elapsed();
        assert!(
            waited >= Duration::from_millis(200) && waited < TIMEOUT,
            "waited {waited:?}"
        );
    }

    /// A launch that connects and never asks mustn't hold up the next one.
    #[test]
    fn silent_client_does_not_block_others() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let Claim::First(_activation) = claim_at(&address, TIMEOUT, None, no_waker()) else {
            panic!("first claim");
        };
        let name = address.as_path().to_fs_name::<GenericFilePath>().unwrap();
        let _silent = Stream::connect(name).unwrap();
        // Before the app gives up on the silent one.
        assert!(matches!(
            claim_at(&address, TIMEOUT / 3, None, no_waker()),
            Claim::Running
        ));
    }

    #[test]
    fn an_overlong_request_is_ignored() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let Claim::First(activation) = claim_at(&address, TIMEOUT, None, no_waker()) else {
            panic!("first claim");
        };
        let name = address.as_path().to_fs_name::<GenericFilePath>().unwrap();
        let mut reader = BufReader::new(Stream::connect(name).unwrap());
        let long = "a".repeat(MAX_REQUEST);
        writeln!(reader.get_mut(), "{ACTIVATE} nameddest={long}").unwrap();
        let mut answer = String::new();
        let _ = reader.read_line(&mut answer);
        assert_eq!(answer, "", "answered");
        assert!(activation.take().is_none());
    }

    #[test]
    fn address_is_short_and_per_path() {
        let a = path_hash(Path::new("/papers/a.pdf"));
        assert_ne!(a, path_hash(Path::new("/papers/b.pdf")));
        assert_eq!(a, path_hash(Path::new("/papers/a.pdf")));
        assert_fits(&a);
    }

    /// Unix socket paths are limited to 104 bytes on macOS (108 on
    /// Linux): the socket called `name` must fit in the socket dir in a
    /// macOS temporary directory, which is per user and as long as this.
    fn assert_fits(name: &str) {
        let temp = Path::new("/var/folders/zz/zyxvpxvq6csfxvn_n0000000000000/T/");
        // An Active Directory uid has 10 digits; macOS leaves it out.
        let dir = fallback_dir(temp, 2_147_483_647, true);
        let path = dir.join(format!("{name}.sock"));
        assert!(path.as_os_str().len() < 104, "{path:?}");
    }

    #[test]
    fn the_app_socket_fits_on_macos() {
        assert_fits(&app_name(Path::new(
            "/Applications/noido.app/Contents/MacOS/noido",
        )));
    }

    #[test]
    fn the_fallback_dir_is_per_user_unless_the_temp_dir_is() {
        let temp = Path::new("/tmp");
        assert_eq!(fallback_dir(temp, 1000, false), temp.join("noido-1000"));
        assert_eq!(fallback_dir(temp, 1000, true), temp.join("noido"));
    }

    /// What the noido on a fresh socket is asked after the launches with
    /// `targets` hand over to it.
    fn handed(targets: &[Option<Target>]) -> Option<Request> {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let Claim::First(activation) = claim_at(&address, TIMEOUT, None, no_waker()) else {
            panic!("first claim");
        };
        for target in targets {
            assert!(matches!(
                claim_at(&address, TIMEOUT, target.as_ref(), no_waker()),
                Claim::Running
            ));
        }
        activation.take()
    }

    #[test]
    fn hand_over_carries_the_page() {
        assert_eq!(
            handed(&[Some(Target::Page(51))]),
            Some(Request {
                target: Some(Target::Page(51))
            })
        );
    }

    #[test]
    fn hand_over_carries_a_place() {
        for place in [Target::Named("sec 2&b".into()), in_text()] {
            assert_eq!(
                handed(&[Some(place.clone())]),
                Some(Request {
                    target: Some(place)
                })
            );
        }
    }

    fn in_text() -> Target {
        Target::Text {
            page: 50,
            at: noido_core::Location { part: 7, char: 1 },
        }
    }

    #[test]
    fn last_hand_over_wins() {
        let page = |p| Some(Target::Page(p));
        assert_eq!(
            handed(&[page(1), page(5)]),
            Some(Request { target: page(5) })
        );
        assert_eq!(handed(&[page(5), None]), Some(Request { target: page(5) }));
    }

    fn request(path: &str, target: Option<Target>) -> OpenRequest {
        OpenRequest {
            path: path.into(),
            target,
        }
    }

    /// Serves `listener` on a thread that waits for one request, answers
    /// it with `outcome`, and returns what it received.
    fn serve_one(listener: AppListener, outcome: Answer) -> thread::JoinHandle<OpenRequest> {
        let requests = listener.serve(no_waker());
        thread::spawn(move || {
            let start = Instant::now();
            loop {
                if let Some((request, mut reply)) = requests.take().pop() {
                    reply.send(outcome);
                    return request;
                }
                assert!(start.elapsed() < Duration::from_secs(30), "no request");
                thread::sleep(Duration::from_millis(5));
            }
        })
    }

    fn first_app(address: &Address) -> AppListener {
        let AppClaim::First(listener) =
            claim_app_at(address, TIMEOUT, ANSWER_TIMEOUT, None, &|_| {})
        else {
            panic!("first claim");
        };
        listener
    }

    #[test]
    fn two_racing_app_claims_make_one_app() {
        // Repeated: the race is lost only now and then without the lock.
        for _ in 0..20 {
            let dir = tempfile::TempDir::new().unwrap();
            let address = dir.path().join("a.sock");
            let start = Arc::new(std::sync::Barrier::new(2));
            let claims: Vec<_> = (0..2)
                .map(|_| {
                    let (address, start) = (address.clone(), start.clone());
                    thread::spawn(move || {
                        start.wait();
                        claim_app_at(&address, TIMEOUT, ANSWER_TIMEOUT, None, &|_| {})
                    })
                })
                .collect();
            // Held until both are counted: a dropped listener frees the address.
            let claims: Vec<AppClaim> = claims.into_iter().map(|t| t.join().unwrap()).collect();
            let firsts = claims
                .iter()
                .filter(|c| matches!(c, AppClaim::First(_)))
                .count();
            let running = claims
                .iter()
                .filter(|c| matches!(c, AppClaim::Running(None)))
                .count();
            assert_eq!((firsts, running), (1, 1));
        }
    }

    #[test]
    fn app_second_claim_sends_the_file() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let served = serve_one(first_app(&address), Answer::Opened { pid: None });
        let sent = request("/papers/a.pdf", Some(Target::Page(4)));
        let claim = claim_app_at(&address, TIMEOUT, ANSWER_TIMEOUT, Some(&sent), &|_| {});
        assert!(matches!(
            claim,
            AppClaim::Running(Some(Answer::Opened { pid: Some(p) })) if p == std::process::id()
        ));
        let got = served.join().unwrap();
        assert_eq!(got.path, PathBuf::from("/papers/a.pdf"));
        assert_eq!(got.target, Some(Target::Page(4)));
    }

    #[test]
    fn app_forward_answer_carries_the_pid() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let served = serve_one(first_app(&address), Answer::Forward { pid: None });
        let sent = request("/a.pdf", None);
        let answer = send_at(&address, &sent, ANSWER_TIMEOUT, &|_| {});
        assert!(matches!(answer,
            Some(Answer::Forward { pid: Some(p) }) if p == std::process::id()));
        assert_eq!(served.join().unwrap().target, None);
    }

    #[test]
    fn app_answer_carries_a_failure() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let served = serve_one(first_app(&address), Answer::Failed("no such file".into()));
        let answer = send_at(&address, &request("/x.pdf", None), ANSWER_TIMEOUT, &|_| {});
        assert!(matches!(answer, Some(Answer::Failed(m)) if m == "no such file"));
        served.join().unwrap();
    }

    #[test]
    fn a_path_with_spaces_arrives_whole() {
        for place in [Target::Named("sec 2&b".into()), in_text()] {
            let dir = tempfile::TempDir::new().unwrap();
            let address = dir.path().join("a.sock");
            let served = serve_one(first_app(&address), Answer::Opened { pid: None });
            let sent = request("/my papers/a b  c.pdf", Some(place.clone()));
            assert!(send_at(&address, &sent, ANSWER_TIMEOUT, &|_| {}).is_some());
            let got = served.join().unwrap();
            assert_eq!(got.path, PathBuf::from("/my papers/a b  c.pdf"));
            assert_eq!(got.target, Some(place));
        }
    }

    #[test]
    fn a_claim_without_a_request_only_checks() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let listener = first_app(&address);
        let requests = listener.serve(no_waker());
        assert!(matches!(
            claim_app_at(&address, TIMEOUT, ANSWER_TIMEOUT, None, &|_| {}),
            AppClaim::Running(None)
        ));
        thread::sleep(Duration::from_millis(100));
        assert!(requests.take().is_empty());
    }

    /// A waker that says on the channel when a request has arrived.
    fn arrivals() -> (Waker, mpsc::Receiver<()>) {
        let (tx, arrived) = mpsc::channel();
        let waker: Waker = Arc::new(move || {
            let _ = tx.send(());
        });
        (waker, arrived)
    }

    /// What the app at `address` writes back to a request for a file, as
    /// it stands on the wire.
    fn raw_answer(address: &Address) -> String {
        let name = address.as_path().to_fs_name::<GenericFilePath>().unwrap();
        let mut reader = BufReader::new(Stream::connect(name).unwrap());
        reader
            .get_mut()
            .set_recv_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        writeln!(reader.get_mut(), "open - /a.pdf").unwrap();
        let mut answer = String::new();
        let _ = reader.read_line(&mut answer);
        answer
    }

    #[test]
    fn a_request_waiting_when_the_app_quits_is_told_so() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let (waker, arrived) = arrivals();
        let requests = first_app(&address).serve(waker);
        let asker = thread::spawn(move || raw_answer(&address));
        arrived.recv_timeout(Duration::from_secs(30)).unwrap();
        requests.quit();
        assert_eq!(asker.join().unwrap(), "quitting\n");
        assert!(requests.take().is_empty());
    }

    #[test]
    fn a_request_arriving_after_the_app_quit_is_told_so() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let (waker, arrived) = arrivals();
        let requests = first_app(&address).serve(waker);
        requests.quit();
        assert_eq!(raw_answer(&address), "quitting\n");
        assert!(requests.take().is_empty());
        assert!(arrived.try_recv().is_err(), "woke an app that is quitting");
    }

    #[test]
    fn a_connection_closed_without_an_answer_is_an_app_that_ends() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let requests = first_app(&address).serve(no_waker());
        let dropper = thread::spawn(move || {
            let start = Instant::now();
            while requests.take().is_empty() {
                assert!(start.elapsed() < Duration::from_secs(30));
                thread::sleep(Duration::from_millis(5));
            }
        });
        let claim = claim_app_at(
            &address,
            TIMEOUT,
            ANSWER_TIMEOUT,
            Some(&request("/a.pdf", None)),
            &|_| {},
        );
        assert!(matches!(claim, AppClaim::Quitting));
        dropper.join().unwrap();
    }

    #[test]
    fn an_app_that_is_quitting_is_claimed_as_such() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let requests = first_app(&address).serve(no_waker());
        requests.quit();
        let sent = request("/a.pdf", None);
        let claim = claim_app_at(&address, TIMEOUT, ANSWER_TIMEOUT, Some(&sent), &|_| {});
        assert!(matches!(claim, AppClaim::Quitting));
        // To a launch waiting for the app it started, nobody has answered.
        assert_eq!(send_at(&address, &sent, ANSWER_TIMEOUT, &|_| {}), None);
    }

    #[test]
    fn a_request_too_long_to_send_is_not_an_app_that_ends() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let _requests = first_app(&address).serve(no_waker());
        let sent = request(&format!("/{}", "a".repeat(MAX_APP_REQUEST)), None);
        let claim = claim_app_at(&address, TIMEOUT, ANSWER_TIMEOUT, Some(&sent), &|_| {});
        assert!(matches!(claim, AppClaim::Running(None)));
    }

    #[test]
    fn the_waker_is_called_on_arrival() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let (waker, arrived) = arrivals();
        let requests = first_app(&address).serve(waker);
        let _ = send_at(
            &address,
            &request("/a.pdf", None),
            Duration::from_millis(200),
            &|_| {},
        );
        arrived.recv_timeout(Duration::from_secs(30)).unwrap();
        assert!(arrived.try_recv().is_err(), "called twice");
        assert_eq!(requests.take().len(), 1);
    }

    #[test]
    fn another_executable_is_another_app() {
        let exe = Path::new("/Applications/Noido.app/Contents/MacOS/noido");
        let a = app_name(exe);
        assert_ne!(a, app_name(Path::new("/tmp/build/noido")));
        assert_eq!(a, app_name(exe));
        assert_fits(&a);
        // Not the socket of a file of the same name.
        assert_ne!(a, path_hash(exe));
    }

    #[test]
    fn send_without_an_app_is_none() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("none.sock");
        assert!(send_at(&address, &request("/a.pdf", None), ANSWER_TIMEOUT, &|_| {}).is_none());
        assert!(!address.exists(), "send must not bind");
    }

    #[test]
    fn stale_app_socket_is_taken_over() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        std::fs::write(&address, "").unwrap();
        let claim = claim_app_at(&address, TIMEOUT, ANSWER_TIMEOUT, None, &|_| {});
        assert!(matches!(claim, AppClaim::First(_)));
    }

    #[test]
    fn an_overlong_app_request_is_ignored() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let requests = first_app(&address).serve(no_waker());
        let name = address.as_path().to_fs_name::<GenericFilePath>().unwrap();
        let mut reader = BufReader::new(Stream::connect(name).unwrap());
        // Far past the limit, so the app hangs up while it is still being
        // written to.
        let long = "a".repeat(64 * MAX_APP_REQUEST);
        // The write may fail when the app hangs up: that is the point.
        let _ = writeln!(reader.get_mut(), "open - /{long}");
        let mut answer = String::new();
        let _ = reader.read_line(&mut answer);
        assert_eq!(answer, "", "answered");
        assert!(requests.take().is_empty());
    }

    /// Answers one request with each of `outcomes`, a moment apart, and
    /// then holds the connection for as long as the test runs.
    fn serve_in_turn(listener: AppListener, outcomes: Vec<Answer>) -> mpsc::Receiver<Reply> {
        let (waker, arrived) = arrivals();
        let requests = listener.serve(waker);
        let (held, holds) = mpsc::channel();
        thread::spawn(move || {
            arrived.recv_timeout(Duration::from_secs(30)).unwrap();
            let (_, mut reply) = requests.take().pop().unwrap();
            for outcome in outcomes {
                reply.send(outcome);
            }
            let _ = held.send(reply);
        });
        holds
    }

    #[test]
    fn a_launch_hears_that_its_file_is_opening_before_it_is_open() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let _held = serve_in_turn(
            first_app(&address),
            vec![Answer::Opening { pid: None }, Answer::Opened { pid: None }],
        );
        let heard = std::cell::RefCell::new(Vec::new());
        let answer = send_at(&address, &request("/a.pdf", None), ANSWER_TIMEOUT, &|pid| {
            heard.borrow_mut().push(pid)
        });
        assert_eq!(*heard.borrow(), [std::process::id()]);
        // No pid: the app came forward already, and the reader may have
        // gone elsewhere since.
        assert_eq!(answer, Some(Answer::Opened { pid: None }));
    }

    #[test]
    fn a_file_still_opening_when_the_wait_ends_is_answered_so() {
        let claim_within = |seconds| {
            let dir = tempfile::TempDir::new().unwrap();
            let address = dir.path().join("a.sock");
            let _held = serve_in_turn(first_app(&address), vec![Answer::Opening { pid: None }]);
            claim_app_at(
                &address,
                TIMEOUT,
                Duration::from_secs(seconds),
                Some(&request("/a.pdf", None)),
                &|_| {},
            )
        };
        // The whole wait is spent, so it is a long one only where the app
        // is slow to say that it is opening the file.
        let claim = [1, 5, 30]
            .into_iter()
            .map(claim_within)
            .find(|claim| !matches!(claim, AppClaim::Running(None)));
        assert!(matches!(
            claim,
            Some(AppClaim::Running(Some(Answer::Opening { .. })))
        ));
    }

    #[test]
    fn a_silent_app_gives_no_answer_in_time() {
        let dir = tempfile::TempDir::new().unwrap();
        let address = dir.path().join("a.sock");
        let name = address.as_path().to_fs_name::<GenericFilePath>().unwrap();
        let _silent = ListenerOptions::new().name(name).create_sync().unwrap();
        let start = Instant::now();
        let claim = claim_app_at(
            &address,
            TIMEOUT,
            Duration::from_millis(200),
            Some(&request("/a.pdf", None)),
            &|_| {},
        );
        assert!(matches!(claim, AppClaim::Running(None)));
        assert!(start.elapsed() < TIMEOUT);
    }

    #[test]
    fn app_answers_parse() {
        assert!(matches!(
            parse_app_answer("opened 7"),
            Some(Answer::Opened { pid: Some(7) })
        ));
        assert!(matches!(
            parse_app_answer("forward 7"),
            Some(Answer::Forward { pid: Some(7) })
        ));
        assert!(matches!(
            parse_app_answer("opened"),
            Some(Answer::Opened { pid: None })
        ));
        assert!(
            matches!(parse_app_answer("failed bad file"), Some(Answer::Failed(m)) if m == "bad file")
        );
        assert_eq!(
            parse_app_answer("opening 7"),
            Some(Answer::Opening { pid: Some(7) })
        );
        assert_eq!(parse_app_answer("quitting"), Some(Answer::Quitting));
        assert!(parse_app_answer("quittingx").is_none());
        assert!(parse_app_answer("openedx").is_none());
        assert!(parse_app_answer("").is_none());
    }

    fn mode(dir: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::symlink_metadata(dir).unwrap().permissions().mode() & 0o777
    }

    fn set_mode(dir: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn socket_dir_is_private_in_the_runtime_dir() {
        let runtime = tempfile::TempDir::new().unwrap();
        let temp = tempfile::TempDir::new().unwrap();
        let dir = socket_dir_in(Some(runtime.path()), temp.path()).unwrap();
        assert_eq!(dir, runtime.path().join("noido"));
        assert_eq!(mode(&dir), 0o700);
    }

    #[test]
    fn socket_dir_without_a_runtime_dir_is_private() {
        let temp = tempfile::TempDir::new().unwrap();
        // Shared, as /tmp is.
        set_mode(temp.path(), 0o1777);
        let dir = socket_dir_in(None, temp.path()).unwrap();
        assert_eq!(
            dir,
            temp.path().join(format!("noido-{}", uid_of(temp.path())))
        );
        assert_eq!(mode(&dir), 0o700);
        // Found again on the next launch.
        assert_eq!(socket_dir_in(None, temp.path()), Ok(dir));
    }

    #[test]
    fn socket_dir_in_a_temp_dir_of_the_users_own_has_no_uid() {
        // As macOS's $TMPDIR.
        let temp = tempfile::TempDir::new().unwrap();
        set_mode(temp.path(), 0o700);
        let dir = socket_dir_in(None, temp.path()).unwrap();
        assert_eq!(dir, temp.path().join("noido"));
        assert_eq!(mode(&dir), 0o700);
    }

    #[test]
    fn a_temp_dir_is_the_users_own_if_others_cannot_write_to_it() {
        let temp = tempfile::TempDir::new().unwrap();
        let uid = uid_of(temp.path());
        for (m, own) in [
            (0o700, true),
            (0o755, true),
            (0o1777, false),
            (0o775, false),
            (0o757, false),
        ] {
            set_mode(temp.path(), m);
            assert_eq!(is_users_own(temp.path(), uid), own, "{m:o}");
        }
        set_mode(temp.path(), 0o700);
        assert!(!is_users_own(temp.path(), uid + 1), "someone else's");
        assert!(!is_users_own(&temp.path().join("missing"), uid));
    }

    fn uid_of(path: &Path) -> u32 {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).unwrap().uid()
    }

    fn refused(runtime: &Path) -> String {
        match socket_dir_in(Some(runtime), runtime) {
            Err(NoDir::Refused(note)) => note,
            other => panic!("not refused: {other:?}"),
        }
    }

    #[test]
    fn socket_dir_not_0700_is_refused_and_left_alone() {
        let runtime = tempfile::TempDir::new().unwrap();
        let dir = runtime.path().join("noido");
        std::fs::create_dir(&dir).unwrap();
        // 0755 as older noidos made it; 0775 under a 002 umask.
        for m in [0o777, 0o775, 0o755, 0o730, 0o750, 0o701, 0o600] {
            set_mode(&dir, m);
            refused(runtime.path());
            assert_eq!(mode(&dir), m, "changed {m:o}");
        }
    }

    #[test]
    fn a_refused_socket_dir_says_what_to_do() {
        let runtime = tempfile::TempDir::new().unwrap();
        let dir = runtime.path().join("noido");
        std::fs::create_dir(&dir).unwrap();
        set_mode(&dir, 0o755);
        assert_eq!(
            refused(runtime.path()),
            format!(
                "noido: not using {} for single-instance hand-over: \
                 its mode is 0755, not 0700; delete it to fix",
                dir.display()
            )
        );
    }

    #[test]
    fn a_socket_dir_of_someone_elses_is_not_to_be_deleted() {
        // In a shared /tmp the user cannot.
        let dir = Path::new("/tmp/noido-1000");
        assert_eq!(
            Refusal::Owner(1001).note(dir),
            "noido: not using /tmp/noido-1000 for single-instance hand-over: \
             it belongs to user 1001; hand-over is off while it is there"
        );
        assert_eq!(
            Refusal::Link.note(dir),
            "noido: not using /tmp/noido-1000 for single-instance hand-over: \
             it is a link; delete it to fix"
        );
    }

    #[test]
    fn socket_dir_is_0700_under_a_lax_umask() {
        // The umask is the process's: this test runs itself again in a
        // child under a 002 one, and checks there.
        const CHILD: &str = "NOIDO_TEST_LAX_UMASK";
        if std::env::var_os(CHILD).is_some() {
            let runtime = tempfile::TempDir::new().unwrap();
            let dir = socket_dir_in(Some(runtime.path()), runtime.path()).unwrap();
            assert_eq!(mode(&dir), 0o700);
            // Tells the parent this test ran: a filter that matched
            // nothing would also exit 0.
            std::process::exit(42);
        }
        let name = module_path!().split_once("::").unwrap().1;
        let output = std::process::Command::new("sh")
            .args(["-c", "umask 002 && exec \"$0\" \"$@\""])
            .arg(std::env::current_exe().unwrap())
            .args([
                &format!("{name}::socket_dir_is_0700_under_a_lax_umask"),
                "--exact",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(42),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn socket_dir_that_is_a_link_is_not_used() {
        let temp = tempfile::TempDir::new().unwrap();
        let elsewhere = temp.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        set_mode(&elsewhere, 0o700);
        std::os::unix::fs::symlink(&elsewhere, temp.path().join("noido")).unwrap();
        refused(temp.path());
    }

    #[test]
    fn socket_dir_that_is_a_file_is_not_used() {
        let temp = tempfile::TempDir::new().unwrap();
        std::fs::write(temp.path().join("noido"), "").unwrap();
        refused(temp.path());
    }

    #[test]
    fn a_relative_runtime_dir_is_no_runtime_dir() {
        // The XDG spec: a relative path is invalid. Taken, the sockets
        // would go wherever noido was started.
        let temp = tempfile::TempDir::new().unwrap();
        let fallback = socket_dir_in(None, temp.path());
        assert!(fallback.is_ok());
        assert_eq!(socket_dir_in(Some(Path::new("")), temp.path()), fallback);
        assert_eq!(socket_dir_in(Some(Path::new("run")), temp.path()), fallback);
    }
}
