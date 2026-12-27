//! Opening another document: the desktop's own file picker, and the
//! window a picked file opens in.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use noido_core::Target;

/// Shows a file's folder in the desktop's file manager. Fakes in tests,
/// which record the file rather than open anything.
pub type ShowFolder = std::sync::Arc<dyn Fn(&Path) + Send + Sync>;

/// Picks a PDF or comic in the desktop's own dialog: noido's window goes along
/// as the dialog's parent, the dialog opens in the directory of the
/// open document when there is one (on macOS where the panel was last),
/// and a picked file is handed to [`OnPicked`].
pub type Pick = Box<dyn Fn(Option<&eframe::Frame>, Option<PathBuf>, OnPicked) + Send>;

/// Takes a picked file.
pub type OnPicked = Arc<dyn Fn(&Path) + Send + Sync>;

/// Opens a document in a new window, at a place if one is given.
pub type Open = Arc<dyn Fn(&Path, Option<Target>) + Send + Sync>;

/// Picks a PDF or comic in the desktop's own file dialog, handing it to
/// `on_picked`; nothing when cancelled.
///
/// The dialog is modal to noido's window: `set_parent` passes the window
/// to the backend, which on Windows owns the dialog to it and on Linux
/// hands it to the xdg portal as the `parent_window`, so the desktop
/// keeps the dialog above noido and the input with noido.
///
/// The call blocks its thread until the desktop answers, so it runs on a
/// thread of its own: Mod+O returns to the window at once, and the
/// window keeps painting while the dialog is up.
#[cfg(not(target_os = "macos"))]
pub fn pick_document(
    frame: Option<&eframe::Frame>,
    directory: Option<PathBuf>,
    on_picked: OnPicked,
) {
    // Built before the thread: borrowing the window ends here.
    let mut dialog = rfd::FileDialog::new().add_filter(
        "PDF, EPUB, comic book or markdown",
        &["pdf", "epub", "cbz", "md", "markdown", "txt"],
    );
    if let Some(frame) = frame {
        dialog = dialog.set_parent(frame);
    }
    if let Some(directory) = &directory {
        dialog = dialog.set_directory(directory);
    }
    std::thread::spawn(move || {
        if let Some(path) = dialog.pick_file() {
            on_picked(&path);
        }
    });
}

/// Picks documents in AppKit's Open panel, the one the app shows by itself
/// too, handing each to `on_picked`; nothing when cancelled. The panel
/// filters by the types noido opens, and it does not block: this returns
/// at once, and every window keeps running while it is up. Main thread
/// only, which every caller is on.
#[cfg(target_os = "macos")]
pub fn pick_document(
    _frame: Option<&eframe::Frame>,
    directory: Option<PathBuf>,
    on_picked: OnPicked,
) {
    noido_macos::pick_documents(directory.as_deref(), move |paths| {
        for path in paths {
            on_picked(&path);
        }
    });
}

/// Why a picked document couldn't be opened, until the window that asked
/// for it has said so.
pub type Unopened = Arc<Mutex<Option<String>>>;

/// Opens documents in new noido windows, each a process of its own, which
/// says itself what is wrong with its document. If the process can't be
/// started, why goes to `unopened`.
///
/// A file that is already open elsewhere is not opened twice: the new
/// process hands over to the window that has it and exits. Unused on
/// macOS, where every window opens files through the shell instead
/// ([`crate::app::NoidoApp::with_requests`]).
pub fn in_new_process(unopened: Unopened) -> Open {
    // Looked up when a document is picked, as noido may be replaced while
    // it runs: the new one is started then.
    let exe = || std::env::current_exe().map_or_else(|_| PathBuf::from("noido"), as_replaced);
    Arc::new(move |path, target| start(&exe(), path, target, &unopened))
}

/// `exe`, as [`std::env::current_exe`] gives it, by the name of the file that
/// replaced it: Linux follows the file that was started, and says
/// "/usr/bin/noido (deleted)" once another has its place.
#[allow(
    clippy::disallowed_methods,
    reason = "often on the window thread, for the program that runs"
)]
fn as_replaced(exe: PathBuf) -> PathBuf {
    let name = exe.file_name().and_then(|name| name.to_str());
    match name.and_then(|name| name.strip_suffix(" (deleted)")) {
        Some(name) if !exe.exists() => exe.with_file_name(name),
        _ => exe,
    }
}

/// The argument that has noido open `path` at `target`: a link, if there
/// is one.
fn argument(path: &Path, target: Option<Target>) -> OsString {
    target
        .and_then(|target| noido_core::place_link(path, &target))
        .map_or_else(|| path.into(), OsString::from)
}

/// Starts `exe` for the document `path`, at `target`.
#[allow(
    clippy::disallowed_methods,
    reason = "often on the window thread, to start noido itself"
)]
fn start(exe: &Path, path: &Path, target: Option<Target>, unopened: &Unopened) {
    // Detached: the new window's output is not ours to show.
    let started = std::process::Command::new(exe)
        .arg(argument(path, target))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Err(e) = started {
        let path = path.display();
        let why = if e.kind() == std::io::ErrorKind::NotFound {
            // "No such file" would seem to be about the document.
            let exe = exe.display();
            format!("{path}: noido itself is no longer at {exe}, so it can't be started")
        } else {
            format!("{path}: cannot start noido: {e}")
        };
        *unopened.lock().unwrap_or_else(|e| e.into_inner()) = Some(why);
    }
}

/// Shows the folder `path` is in, in the desktop's file manager. On macOS
/// Finder opens with `path` selected where it has been written, and at the
/// folder itself where it has not; elsewhere the folder opens. A desktop
/// with no file manager to call gets nothing, quietly.
#[allow(
    clippy::disallowed_methods,
    reason = "on the window thread, to start a program of the desktop"
)]
pub fn show_folder(path: &Path) {
    // Detached: the file manager's output is not ours to show.
    let _ = show_folder_command(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// The command [`show_folder`] runs.
#[allow(
    clippy::disallowed_methods,
    reason = "on the window thread, for a small file of noido's own"
)]
fn show_folder_command(path: &Path) -> std::process::Command {
    // Finder opens with the file selected where it has been written.
    #[cfg(target_os = "macos")]
    if path.exists() {
        let mut command = std::process::Command::new("open");
        command.arg("-R").arg(path);
        return command;
    }
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(windows)]
    let program = "explorer";
    // Everything else is a freedesktop desktop, which is not only Linux's:
    // the BSDs run GNOME and KDE too, and xdg-open is theirs as well.
    #[cfg(not(any(windows, target_os = "macos")))]
    let program = "xdg-open";
    let mut command = std::process::Command::new(program);
    command.arg(path.parent().unwrap_or(path));
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is told of starting `exe` for a document.
    fn told(exe: &Path) -> String {
        let unopened = Unopened::default();
        start(exe, Path::new("/books/x.pdf"), None, &unopened);
        unopened.lock().unwrap().take().expect("nothing told")
    }

    #[cfg(unix)]
    #[test]
    fn a_new_noido_is_told_the_file_and_the_place() {
        // As the new process reads it.
        let read = |path: &str, target: Option<Target>| {
            noido_core::parse_argument(&argument(Path::new(path), target)).unwrap()
        };
        let places = [
            None,
            Some(Target::Page(3)),
            Some(Target::Page(usize::MAX - 1)),
            Some(Target::Named("sec 2.1&page=9".into())),
            Some(Target::Text {
                page: 50,
                at: noido_core::Location {
                    part: 7,
                    char: 1234,
                },
            }),
        ];
        for path in ["/books/x.pdf", "/books/a#b (1)?%20.pdf"] {
            for place in &places {
                let opening = read(path, place.clone());
                assert_eq!(opening.path, Path::new(path), "{place:?}");
                assert_eq!(&opening.target, place, "{path}");
            }
        }
    }

    #[test]
    fn a_noido_that_is_gone_is_said_to_be_what_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("noido");
        assert_eq!(
            told(&exe),
            format!(
                "/books/x.pdf: noido itself is no longer at {}, so it can't be started",
                exe.display()
            )
        );
    }

    #[test]
    fn a_noido_that_cannot_be_started_is_told() {
        let dir = tempfile::tempdir().unwrap();
        // A folder is no program.
        let why = told(dir.path());
        assert!(
            why.starts_with("/books/x.pdf: cannot start noido: "),
            "{why}"
        );
    }

    /// Linux adds the suffix to the path of a program whose file was
    /// replaced, by an update say, while it runs.
    #[test]
    fn a_replaced_noido_is_started_from_where_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("noido");
        let replaced = dir.path().join("noido (deleted)");
        // Gone altogether: said by its real name too.
        assert_eq!(as_replaced(replaced.clone()), exe);
        std::fs::write(&exe, "").unwrap();
        assert_eq!(as_replaced(replaced.clone()), exe);
        assert_eq!(as_replaced(exe.clone()), exe);
        // One that is really called that.
        std::fs::write(&replaced, "").unwrap();
        assert_eq!(as_replaced(replaced.clone()), replaced);
    }

    fn args(command: &std::process::Command) -> Vec<String> {
        command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn the_folder_opens_in_the_desktops_file_manager() {
        let command = show_folder_command(std::path::Path::new("/state/noido/docs/ab.toml"));
        assert_eq!(command.get_program(), "xdg-open");
        assert_eq!(args(&command), ["/state/noido/docs"]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_file_opens_selected_in_finder() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ab.toml");
        std::fs::write(&file, "").unwrap();
        let command = show_folder_command(&file);
        assert_eq!(command.get_program(), "open");
        assert_eq!(args(&command), ["-R", file.to_str().unwrap()]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_not_written_yet_opens_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ab.toml");
        let command = show_folder_command(&file);
        assert_eq!(args(&command), [dir.path().to_str().unwrap()]);
    }
}
