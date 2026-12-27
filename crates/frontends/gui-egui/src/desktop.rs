//! `noido --install` / `--uninstall`: register noido with the Linux desktop
//! through a `.desktop` file, so file managers offer it for PDFs and comics.
//! The default apps are the user's to choose; this never touches them.

#![allow(
    clippy::disallowed_methods,
    reason = "for --install, which has no window"
)]

use std::io;
use std::path::{Path, PathBuf};

use crate::icon;

/// The file's name, which is also what the desktop calls the app.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub const FILE_NAME: &str = "noido.desktop";

/// The icon's file name; `Icon=noido` in the entry finds it by this name.
pub const ICON_FILE_NAME: &str = "noido.svg";

/// The line marking an entry as noido's own, so `--uninstall` leaves alone
/// a `noido.desktop` someone else wrote.
#[cfg_attr(target_os = "macos", allow(dead_code))]
const MARKER: &str = "X-Noido-Installed=true";

/// The `Comment` lines of the entries noido wrote before [`MARKER`]; with
/// `Name=noido` they tell such an entry apart from one noido didn't write.
#[cfg_attr(target_os = "macos", allow(dead_code))]
const OLD_COMMENTS: [&str; 2] = [
    "Comment=Read PDFs and take notes",
    "Comment=Read PDFs and comics, and take notes",
];

/// Rebuilds the MIME type cache of an applications directory.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub const REFRESH_TOOL: &str = "update-desktop-database";

/// Where things go: the applications directory and the binary to launch.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub struct Places {
    pub applications: PathBuf,
    /// The `hicolor` icon theme's directory.
    pub icon_theme: PathBuf,
    pub exe: PathBuf,
}

/// One change to the system.
#[cfg_attr(target_os = "macos", allow(dead_code))]
#[derive(Debug, PartialEq)]
pub enum Step {
    /// Write the `.desktop` file or the icon; `replaces` when a different
    /// one is there.
    Write {
        path: PathBuf,
        contents: String,
        replaces: bool,
    },
    Remove(PathBuf),
    /// Set the directory's modification time to now. GTK and GNOME Shell
    /// rescan an icon theme (and distrust its cache) only when the theme's
    /// own directory is newer; a file added deeper down doesn't change it.
    Touch(PathBuf),
    /// Run [`REFRESH_TOOL`] on the directory.
    Refresh(PathBuf),
}

/// What a command will do.
#[cfg_attr(target_os = "macos", allow(dead_code))]
#[derive(Debug, PartialEq)]
pub enum Plan {
    /// Already done; says why.
    Nothing(String),
    Steps(Vec<Step>),
}

/// The `.desktop` file launching `exe`. `TryExec` names it too, so the
/// desktop hides the entry once the binary is gone (e.g. a `cargo clean`).
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn desktop_entry(exe: &Path) -> Result<String, String> {
    let exe = exe
        .to_str()
        .ok_or_else(|| format!("{} is not valid UTF-8", exe.display()))?;
    Ok(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=noido\n\
         GenericName=PDF and comic reader\n\
         Comment=Read PDFs and comics, and take notes\n\
         Exec={} %u\n\
         TryExec={}\n\
         Icon=noido\n\
         Terminal=false\n\
         StartupNotify=true\n\
         StartupWMClass=noido\n\
         MimeType=application/pdf;application/vnd.comicbook+zip;x-scheme-handler/noido;\n\
         Categories=Office;Viewer;\n\
         {MARKER}\n",
        exec_argument(exe),
        // A plain string: only the key file's own escape applies.
        exe.replace('\\', "\\\\")
    ))
}

/// `arg` as written in an `Exec` value: quoted when it holds a reserved
/// character, `%` doubled, and backslashes doubled again for the key file's
/// own escaping.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn exec_argument(arg: &str) -> String {
    const RESERVED: &str = " \t\n\"'\\><~|&;$*?#()`";
    let quoted = if arg.chars().any(|c| RESERVED.contains(c)) {
        let mut q = String::from("\"");
        for c in arg.chars() {
            if matches!(c, '"' | '`' | '$' | '\\') {
                q.push('\\');
            }
            q.push(c);
        }
        q.push('"');
        q
    } else {
        arg.to_owned()
    };
    quoted.replace('%', "%%").replace('\\', "\\\\")
}

/// Writes the icon, then the entry that names it, each only when missing or
/// different; so an install from before the icon gets just the icon.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn plan_install(places: &Places) -> Result<Plan, String> {
    let path = places.applications.join(FILE_NAME);
    let icon = write_if_different(places.icon_path(), icon::SVG.to_owned())
        .map(|write| [write, Step::Touch(places.icon_theme.clone())]);
    let entry = write_if_different(path.clone(), desktop_entry(&places.exe)?);
    let refresh = entry.is_some();
    let mut steps: Vec<Step> = icon.into_iter().flatten().chain(entry).collect();
    if steps.is_empty() {
        return Ok(Plan::Nothing(format!(
            "Already installed: {}",
            path.display()
        )));
    }
    if refresh {
        steps.push(Step::Refresh(places.applications.clone()));
    }
    Ok(Plan::Steps(steps))
}

/// A step writing `contents` to `path`, unless they are there already.
fn write_if_different(path: PathBuf, contents: String) -> Option<Step> {
    // As bytes: a file that isn't text is still there to be replaced.
    let existing = std::fs::read(&path).ok();
    (existing.as_deref() != Some(contents.as_bytes())).then(|| Step::Write {
        path,
        contents,
        replaces: existing.is_some(),
    })
}

/// Whether noido wrote this entry: it has [`MARKER`], or it is an older
/// noido's, from before the marker.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn written_by_noido(entry: &str) -> bool {
    let has = |line: &str| entry.lines().any(|l| l.trim_end() == line);
    has(MARKER) || (has("Name=noido") && OLD_COMMENTS.iter().any(|c| has(c)))
}

/// Removes the entry and the icon, whichever is there. An entry noido didn't
/// write is kept, and the icon with it, since the entry may name it.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn plan_uninstall(places: &Places) -> Plan {
    let path = places.applications.join(FILE_NAME);
    let icon = places.icon_path();
    // As bytes, lossily: a file that isn't text isn't noido's.
    if path.exists()
        && !std::fs::read(&path).is_ok_and(|b| written_by_noido(&String::from_utf8_lossy(&b)))
    {
        return Plan::Nothing(format!("Keeping {}: not written by noido", path.display()));
    }
    // Past the early return, an entry that is there is noido's.
    let entry_ours = path.exists();
    let icon_there = icon.exists();
    let mut steps: Vec<Step> = [(path.clone(), entry_ours), (icon, icon_there)]
        .into_iter()
        .filter(|(_, remove)| *remove)
        .map(|(p, _)| Step::Remove(p))
        .collect();
    if steps.is_empty() {
        return Plan::Nothing(format!("Not installed: no {}", path.display()));
    }
    if icon_there {
        steps.push(Step::Touch(places.icon_theme.clone()));
    }
    if entry_ours {
        steps.push(Step::Refresh(places.applications.clone()));
    }
    Plan::Steps(steps)
}

/// One line for the list shown before asking.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn describe(step: &Step) -> String {
    match step {
        Step::Write {
            path,
            replaces: false,
            ..
        } => format!("Write {}", path.display()),
        Step::Write {
            path,
            replaces: true,
            ..
        } => {
            format!("Replace {} (it differs from this noido's)", path.display())
        }
        Step::Remove(path) => format!("Remove {}", path.display()),
        Step::Touch(dir) => format!(
            "Touch {}, so the desktop looks for new icons",
            dir.display()
        ),
        Step::Refresh(dir) => format!("Run {REFRESH_TOOL} {}", dir.display()),
    }
}

/// Whether the answer to "Proceed? [y/N]" goes ahead; `None` is end of input.
pub fn confirmed(answer: Option<&str>) -> bool {
    answer.is_some_and(|a| a.trim_start().starts_with(['y', 'Y']))
}

/// Carries out the steps in order. Returns notes to show, e.g. a skipped
/// refresh; stops at the first failure.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn carry_out(steps: &[Step], refresh_tool: &str) -> Result<Vec<String>, String> {
    let mut notes = Vec::new();
    for step in steps {
        match step {
            Step::Write { path, contents, .. } => {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)
                        .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
                }
                std::fs::write(path, contents)
                    .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            }
            Step::Remove(path) => std::fs::remove_file(path)
                .map_err(|e| format!("cannot remove {}: {e}", path.display()))?,
            Step::Touch(dir) => std::fs::File::open(dir)
                .and_then(|d| d.set_modified(std::time::SystemTime::now()))
                .map_err(|e| format!("cannot touch {}: {e}", dir.display()))?,
            // The desktop finds the file without the cache too, so a refresh
            // that doesn't happen is a note, not a failure.
            Step::Refresh(dir) => {
                match std::process::Command::new(refresh_tool).arg(dir).status() {
                    Ok(status) if status.success() => {}
                    Ok(status) => notes.push(format!("{refresh_tool} failed ({status})")),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        notes.push(format!("Skipped {refresh_tool}: not installed"));
                    }
                    Err(e) => notes.push(format!("Skipped {refresh_tool}: {e}")),
                }
            }
        }
    }
    Ok(notes)
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
impl Places {
    /// Where the icon goes: the theme's scalable app icons.
    pub fn icon_path(&self) -> PathBuf {
        self.icon_theme.join("scalable/apps").join(ICON_FILE_NAME)
    }

    /// This system's applications directory and the running binary.
    fn here() -> Result<Self, String> {
        if !cfg!(target_os = "linux") {
            return Err("--install and --uninstall are for Linux desktops only".into());
        }
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::home_dir().map(|home| home.join(".local/share")))
            .ok_or("cannot find your home directory")?;
        let exe = std::env::current_exe()
            .and_then(|exe| exe.canonicalize())
            .map_err(|e| format!("cannot find the noido binary: {e}"))?;
        Ok(Self {
            applications: data_home.join("applications"),
            icon_theme: data_home.join("icons/hicolor"),
            exe,
        })
    }
}

/// `noido --install`; `yes` skips the question.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn install(yes: bool) -> Result<(), String> {
    let places = Places::here()?;
    println!("This adds noido to your desktop's apps for PDFs and comics, launching");
    println!(
        "{}. Your default apps stay as they are.",
        places.exe.display()
    );
    proceed(plan_install(&places)?, yes)
}

/// `noido --uninstall`; `yes` skips the question.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn uninstall(yes: bool) -> Result<(), String> {
    let places = Places::here()?;
    println!("This removes noido from your desktop's apps.");
    proceed(plan_uninstall(&places), yes)
}

/// Prints the lines indented, between blank lines.
pub fn print_steps(lines: &[String]) {
    println!();
    for line in lines {
        println!("  {line}");
    }
    println!();
}

/// Prints the lines indented and asks "Proceed? [y/N]"; whether to go ahead.
pub fn ask_to_proceed(lines: &[String]) -> Result<bool, String> {
    print_steps(lines);
    print!("Proceed? [y/N] ");
    io::Write::flush(&mut io::stdout()).map_err(|e| e.to_string())?;
    let mut answer = String::new();
    let read = io::stdin()
        .read_line(&mut answer)
        .map_err(|e| e.to_string())?;
    if read == 0 {
        // No answer was typed, so the prompt's line is still open.
        println!();
    }
    Ok(confirmed((read > 0).then_some(answer.as_str())))
}

/// The line shown for a plan with nothing to do.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn nothing_to_do(why: &str) -> String {
    format!("{why}. Nothing to do.")
}

/// Shows the steps, asks unless `yes`, and carries them out on a yes.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn proceed(plan: Plan, yes: bool) -> Result<(), String> {
    let steps = match plan {
        Plan::Nothing(why) => {
            println!("{}", nothing_to_do(&why));
            return Ok(());
        }
        Plan::Steps(steps) => steps,
    };
    let lines: Vec<String> = steps.iter().map(describe).collect();
    if yes {
        print_steps(&lines);
    } else if !ask_to_proceed(&lines)? {
        println!("Nothing changed.");
        return Ok(());
    }
    for note in carry_out(&steps, REFRESH_TOOL)? {
        println!("{note}");
    }
    println!("Done.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("noido-desktop-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn places(dir: &Path) -> Places {
        Places {
            applications: dir.join("applications"),
            icon_theme: dir.join("icons/hicolor"),
            exe: PathBuf::from("/opt/noido/noido"),
        }
    }

    /// Writes the entry and the icon as an install would.
    fn installed(places: &Places) {
        std::fs::create_dir_all(&places.applications).unwrap();
        std::fs::create_dir_all(places.icon_path().parent().unwrap()).unwrap();
        let entry = desktop_entry(&places.exe).unwrap();
        std::fs::write(places.applications.join(FILE_NAME), entry).unwrap();
        std::fs::write(places.icon_path(), icon::SVG).unwrap();
    }

    #[test]
    fn entry_launches_the_binary_for_pdfs() {
        let entry = desktop_entry(Path::new("/opt/noido/noido")).unwrap();
        let lines: Vec<&str> = entry.lines().collect();
        assert_eq!(lines[0], "[Desktop Entry]");
        for line in [
            "Type=Application",
            "Name=noido",
            "GenericName=PDF and comic reader",
            "Comment=Read PDFs and comics, and take notes",
            "Exec=/opt/noido/noido %u",
            "TryExec=/opt/noido/noido",
            "Icon=noido",
            "Terminal=false",
            "StartupNotify=true",
            "StartupWMClass=noido",
            "MimeType=application/pdf;application/vnd.comicbook+zip;x-scheme-handler/noido;",
            "Categories=Office;Viewer;",
            "X-Noido-Installed=true",
        ] {
            assert!(lines.contains(&line), "missing {line:?} in\n{entry}");
        }
    }

    #[test]
    fn entry_quotes_a_path_with_reserved_characters() {
        let entry = desktop_entry(Path::new("/home/a b/$x/no\"ido")).unwrap();
        // Quoted per the Exec rules, then backslashes doubled for the file.
        assert!(
            entry.contains("Exec=\"/home/a b/\\\\$x/no\\\\\"ido\" %u\n"),
            "{entry}"
        );
    }

    #[test]
    fn entry_try_exec_names_the_path_unquoted() {
        // TryExec is a plain path: no Exec quoting, no `%` doubling; only
        // the key file's own backslash escape.
        let entry = desktop_entry(Path::new("/home/a b/100%/x\\y/noido")).unwrap();
        assert!(
            entry.contains("\nTryExec=/home/a b/100%/x\\\\y/noido\n"),
            "{entry}"
        );
    }

    #[test]
    fn entry_doubles_percent_signs() {
        let entry = desktop_entry(Path::new("/opt/100%/noido")).unwrap();
        assert!(entry.contains("Exec=/opt/100%%/noido %u\n"), "{entry}");
    }

    #[test]
    fn fresh_install_writes_the_icon_and_the_file_and_refreshes() {
        let dir = temp_dir("fresh");
        let places = places(&dir);
        assert_eq!(
            plan_install(&places).unwrap(),
            Plan::Steps(vec![
                Step::Write {
                    path: places.icon_path(),
                    contents: icon::SVG.to_owned(),
                    replaces: false,
                },
                Step::Touch(places.icon_theme.clone()),
                Step::Write {
                    path: places.applications.join(FILE_NAME),
                    contents: desktop_entry(&places.exe).unwrap(),
                    replaces: false,
                },
                Step::Refresh(places.applications.clone()),
            ])
        );
    }

    #[test]
    fn install_over_the_same_files_does_nothing() {
        let dir = temp_dir("same");
        let places = places(&dir);
        installed(&places);
        assert!(matches!(plan_install(&places).unwrap(), Plan::Nothing(_)));
    }

    #[test]
    fn install_with_the_icon_missing_writes_only_the_icon() {
        let dir = temp_dir("icon-missing");
        let places = places(&dir);
        installed(&places);
        std::fs::remove_file(places.icon_path()).unwrap();
        assert_eq!(
            plan_install(&places).unwrap(),
            Plan::Steps(vec![
                Step::Write {
                    path: places.icon_path(),
                    contents: icon::SVG.to_owned(),
                    replaces: false,
                },
                Step::Touch(places.icon_theme.clone()),
            ])
        );
    }

    #[test]
    fn install_over_a_different_icon_replaces_only_the_icon() {
        let dir = temp_dir("icon-different");
        let places = places(&dir);
        installed(&places);
        std::fs::write(places.icon_path(), "<svg/>").unwrap();
        let Plan::Steps(steps) = plan_install(&places).unwrap() else {
            panic!("expected steps");
        };
        assert_eq!(steps.len(), 2, "{steps:?}");
        assert!(matches!(&steps[0], Step::Write { path, replaces: true, .. }
            if *path == places.icon_path()));
        assert_eq!(steps[1], Step::Touch(places.icon_theme.clone()));
    }

    #[test]
    fn install_over_a_different_file_replaces_it() {
        let dir = temp_dir("different");
        let places = places(&dir);
        installed(&places);
        std::fs::write(
            places.applications.join(FILE_NAME),
            "[Desktop Entry]\nExec=/old %f\n",
        )
        .unwrap();
        let Plan::Steps(steps) = plan_install(&places).unwrap() else {
            panic!("expected steps");
        };
        assert_eq!(steps.len(), 2, "{steps:?}");
        assert!(matches!(steps[0], Step::Write { replaces: true, .. }));
        assert!(
            describe(&steps[0]).starts_with("Replace "),
            "{}",
            describe(&steps[0])
        );
        assert_eq!(steps[1], Step::Refresh(places.applications.clone()));
    }

    #[test]
    fn install_over_a_file_that_is_not_text_replaces_it() {
        let dir = temp_dir("icon-binary");
        let places = places(&dir);
        installed(&places);
        std::fs::write(places.icon_path(), [0xff, 0xfe, 0x00]).unwrap();
        let Plan::Steps(steps) = plan_install(&places).unwrap() else {
            panic!("expected steps");
        };
        assert!(
            describe(&steps[0]).starts_with("Replace "),
            "{}",
            describe(&steps[0])
        );
    }

    #[test]
    fn uninstall_removes_the_file_and_the_icon_and_refreshes() {
        let dir = temp_dir("uninstall");
        let places = places(&dir);
        installed(&places);
        assert_eq!(
            plan_uninstall(&places),
            Plan::Steps(vec![
                Step::Remove(places.applications.join(FILE_NAME)),
                Step::Remove(places.icon_path()),
                Step::Touch(places.icon_theme.clone()),
                Step::Refresh(places.applications.clone())
            ])
        );
    }

    /// The entry the first noido wrote: no icon of its own, no marker.
    const FIRST_ENTRY: &str = "[Desktop Entry]\nType=Application\nName=noido\n\
        GenericName=PDF Reader\nComment=Read PDFs and take notes\n\
        Exec=/opt/noido/noido %f\nIcon=x-office-document\nTerminal=false\n\
        StartupNotify=true\nStartupWMClass=noido\nMimeType=application/pdf;\n\
        Categories=Office;Viewer;\n";

    /// An entry noido didn't write, e.g. the user's own.
    const OTHER_ENTRY: &str = "[Desktop Entry]\nType=Application\nName=noido\n\
        Exec=/usr/bin/noido %f\nMimeType=application/pdf;\n";

    #[test]
    fn uninstall_with_only_the_file_removes_it_and_refreshes() {
        // As left by a noido from before the icon.
        let dir = temp_dir("uninstall-no-icon");
        let places = places(&dir);
        let path = places.applications.join(FILE_NAME);
        std::fs::create_dir_all(&places.applications).unwrap();
        std::fs::write(&path, FIRST_ENTRY).unwrap();
        assert_eq!(
            plan_uninstall(&places),
            Plan::Steps(vec![
                Step::Remove(path),
                Step::Refresh(places.applications.clone())
            ])
        );
    }

    #[test]
    fn uninstall_with_only_the_icon_removes_it() {
        let dir = temp_dir("uninstall-only-icon");
        let places = places(&dir);
        installed(&places);
        std::fs::remove_file(places.applications.join(FILE_NAME)).unwrap();
        assert_eq!(
            plan_uninstall(&places),
            Plan::Steps(vec![
                Step::Remove(places.icon_path()),
                Step::Touch(places.icon_theme.clone()),
            ])
        );
    }

    #[test]
    fn uninstall_keeps_an_entry_noido_did_not_write_and_the_icon() {
        // The entry may use `Icon=noido`, so the icon stays with it.
        let dir = temp_dir("uninstall-other");
        let places = places(&dir);
        installed(&places);
        let path = places.applications.join(FILE_NAME);
        std::fs::write(&path, OTHER_ENTRY).unwrap();
        let keeping = format!("Keeping {}: not written by noido", path.display());
        assert_eq!(plan_uninstall(&places), Plan::Nothing(keeping.clone()));
        assert_eq!(
            nothing_to_do(&keeping),
            format!(
                "Keeping {}: not written by noido. Nothing to do.",
                path.display()
            )
        );
        std::fs::remove_file(places.icon_path()).unwrap();
        assert_eq!(plan_uninstall(&places), Plan::Nothing(keeping));
    }

    #[test]
    fn uninstall_without_the_file_does_nothing_and_names_it() {
        let dir = temp_dir("not-installed-named");
        let places = places(&dir);
        let path = places.applications.join(FILE_NAME);
        assert_eq!(
            plan_uninstall(&places),
            Plan::Nothing(format!("Not installed: no {}", path.display()))
        );
    }

    #[test]
    fn uninstall_removes_an_entry_from_before_the_marker() {
        // The comics-era entry, as written before the marker.
        let dir = temp_dir("uninstall-pre-marker");
        let places = places(&dir);
        let path = places.applications.join(FILE_NAME);
        let entry = desktop_entry(&places.exe).unwrap();
        let old = entry.replace(&format!("{MARKER}\n"), "");
        assert!(
            old.contains(OLD_COMMENTS[1]) && !old.contains(MARKER),
            "{old}"
        );
        std::fs::create_dir_all(&places.applications).unwrap();
        std::fs::write(&path, old).unwrap();
        assert_eq!(
            plan_uninstall(&places),
            Plan::Steps(vec![
                Step::Remove(path),
                Step::Refresh(places.applications.clone())
            ])
        );
    }

    #[test]
    fn uninstall_removes_a_marked_entry_edited_by_hand() {
        let dir = temp_dir("uninstall-marked-edited");
        let places = places(&dir);
        let path = places.applications.join(FILE_NAME);
        let entry = desktop_entry(&places.exe).unwrap();
        let edited = entry.replace("Name=noido\n", "Name=My reader\n");
        assert_ne!(edited, entry);
        std::fs::create_dir_all(&places.applications).unwrap();
        std::fs::write(&path, edited).unwrap();
        assert_eq!(
            plan_uninstall(&places),
            Plan::Steps(vec![
                Step::Remove(path),
                Step::Refresh(places.applications.clone())
            ])
        );
    }

    #[test]
    fn steps_describe_themselves() {
        let path = PathBuf::from("/a/noido.desktop");
        let write = Step::Write {
            path: path.clone(),
            contents: String::new(),
            replaces: false,
        };
        assert_eq!(describe(&write), "Write /a/noido.desktop");
        assert_eq!(describe(&Step::Remove(path)), "Remove /a/noido.desktop");
        assert_eq!(
            describe(&Step::Touch(PathBuf::from("/a/hicolor"))),
            "Touch /a/hicolor, so the desktop looks for new icons"
        );
        assert_eq!(
            describe(&Step::Refresh(PathBuf::from("/a"))),
            "Run update-desktop-database /a"
        );
    }

    #[test]
    fn only_yes_goes_ahead() {
        for yes in ["y", "Y", "yes", "y\n", " Yes\n"] {
            assert!(confirmed(Some(yes)), "{yes:?}");
        }
        for no in ["n", "", "\n", "no", "sure"] {
            assert!(!confirmed(Some(no)), "{no:?}");
        }
        assert!(!confirmed(None));
    }

    #[test]
    fn carrying_out_install_and_uninstall() {
        let dir = temp_dir("carry-out");
        let places = places(&dir);
        let Plan::Steps(install) = plan_install(&places).unwrap() else {
            panic!("expected steps");
        };
        // A tool that doesn't exist: skipped with a note.
        let notes = carry_out(&install, "noido-no-such-tool").unwrap();
        assert_eq!(notes.len(), 1);
        assert!(notes[0].contains("noido-no-such-tool"), "{notes:?}");
        let path = places.applications.join(FILE_NAME);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            desktop_entry(&places.exe).unwrap()
        );
        let icon_path = places.icon_path();
        assert_eq!(std::fs::read_to_string(&icon_path).unwrap(), icon::SVG);

        let Plan::Steps(uninstall) = plan_uninstall(&places) else {
            panic!("expected steps");
        };
        carry_out(&uninstall, "noido-no-such-tool").unwrap();
        assert!(!path.exists());
        assert!(!icon_path.exists());
    }

    #[test]
    fn yes_carries_out_without_asking() {
        let dir = temp_dir("yes");
        let places = places(&dir);
        proceed(plan_install(&places).unwrap(), true).unwrap();
        assert!(places.applications.join(FILE_NAME).exists());
        assert!(places.icon_path().exists());
    }

    #[test]
    fn touching_makes_the_theme_newer() {
        let dir = temp_dir("touch");
        std::fs::create_dir_all(&dir).unwrap();
        let long_ago = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1 << 30);
        std::fs::File::open(&dir)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
        carry_out(&[Step::Touch(dir.clone())], "noido-no-such-tool").unwrap();
        let modified = std::fs::metadata(&dir).unwrap().modified().unwrap();
        assert!(modified > long_ago, "{modified:?}");
    }

    #[test]
    fn a_failing_refresh_is_reported() {
        let dir = temp_dir("refresh-fails");
        std::fs::create_dir_all(&dir).unwrap();
        let notes = carry_out(&[Step::Refresh(dir)], "false").unwrap();
        assert_eq!(notes.len(), 1, "{notes:?}");
    }
}
