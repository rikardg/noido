//! noido's settings, in `settings.toml` in the platform's directory for
//! application config: what a new document opens with, the paper
//! colour, and whether notes are shown.

use std::fs;
use std::io;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use directories::ProjectDirs;
use noido_core::{Defaults, Paper, StartZoom};
use serde::Serialize;

mod presets;
mod text;

pub use presets::{Change, PresetsFile, SaveError, fresh_id};

const VERSION: u32 = 1;
const FILE_NAME: &str = "settings.toml";

/// Everything the reader can set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// The view a document with no saved state opens with.
    pub new_documents: Defaults,
    /// The colour pages are shown on, in every document.
    pub paper: Paper,
    /// Every note's card shown, in every document (`Shift+N`).
    pub show_notes: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            new_documents: Defaults::default(),
            paper: Paper::default(),
            // Notes are written to be read.
            show_notes: true,
        }
    }
}

impl Settings {
    /// These, but for each that `from` and `to` have otherwise: that is as in
    /// `to`.
    #[must_use]
    pub fn with_changes(self, from: &Self, to: &Self) -> Self {
        fn pick<T: PartialEq>(now: T, from: T, to: T) -> T {
            if from == to { now } else { to }
        }
        // By name, so that a new setting can't be left out.
        let Self {
            new_documents:
                Defaults {
                    zoom,
                    zoom_percent,
                    continuous,
                    dual,
                    odd_left,
                    gapless,
                    sidebar,
                },
            paper,
            show_notes,
        } = self;
        let (a, b) = (&from.new_documents, &to.new_documents);
        Self {
            new_documents: Defaults {
                zoom: pick(zoom, a.zoom, b.zoom),
                zoom_percent: pick(zoom_percent, a.zoom_percent, b.zoom_percent),
                continuous: pick(continuous, a.continuous, b.continuous),
                dual: pick(dual, a.dual, b.dual),
                odd_left: pick(odd_left, a.odd_left, b.odd_left),
                gapless: pick(gapless, a.gapless, b.gapless),
                sidebar: pick(sidebar, a.sidebar, b.sidebar),
            },
            paper: pick(paper, from.paper, to.paper),
            show_notes: pick(show_notes, from.show_notes, to.show_notes),
        }
    }
}

/// `noido` under the `XDG_CONFIG_HOME` value if it is an absolute path;
/// unset, empty or relative values (which the XDG spec says to ignore)
/// give whatever `fallback` does.
fn config_dir(
    xdg: Option<std::ffi::OsString>,
    fallback: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    match xdg.map(PathBuf::from) {
        Some(base) if base.is_absolute() => Some(base.join("noido")),
        _ => fallback(),
    }
}

/// noido's config directory: see [`SettingsFile::open_default`].
fn default_dir() -> Option<PathBuf> {
    config_dir(std::env::var_os("XDG_CONFIG_HOME"), || {
        let dirs = ProjectDirs::from("", "", "noido")?;
        Some(dirs.config_dir().to_path_buf())
    })
}

/// Why a settings file couldn't be read.
#[derive(Debug)]
pub enum LoadError {
    /// The file couldn't be read.
    Io(io::Error),
    /// The file isn't noido's settings: bad TOML, or a `version` that isn't
    /// a version number this noido could have written.
    Syntax(String),
    /// The file belongs to another version of noido.
    Version(u32),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => error.fmt(f),
            Self::Syntax(message) => message.fmt(f),
            Self::Version(version) => write!(
                f,
                "the settings file is version {version}, but this noido reads version {VERSION}"
            ),
        }
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Syntax(_) | Self::Version(_) => None,
        }
    }
}

/// The settings file.
#[derive(Clone)]
pub struct SettingsFile {
    path: PathBuf,
}

impl SettingsFile {
    /// `settings.toml` in `dir`.
    pub fn at(dir: &Path) -> Self {
        Self {
            path: dir.join(FILE_NAME),
        }
    }

    /// noido's config directory: `$XDG_CONFIG_HOME/noido` when that is set
    /// to an absolute path, on every platform; otherwise the platform's own
    /// (the roaming application data directory on Windows, Application
    /// Support on macOS).
    pub fn open_default() -> Option<Self> {
        Some(Self::at(&default_dir()?))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The settings; the defaults without a file. A missing field, or one
    /// holding a value of the wrong type, takes its default and costs only
    /// itself; a key so mended is named on stderr. A well-typed value noido
    /// doesn't know (an unknown zoom name, a percentage out of range) is
    /// mended silently. A file that isn't settings, or is another version's,
    /// is a [`LoadError`], and is left alone.
    pub fn load(&self) -> Result<Settings, LoadError> {
        let read = self.read()?;
        Ok(read.map_or_else(Settings::default, |(settings, ..)| settings))
    }

    /// The settings, with the text and the table they are in; `None` without
    /// a file.
    fn read(&self) -> Result<Option<(Settings, String, toml::Table)>, LoadError> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(e) if is_missing(&e) => return Ok(None),
            Err(e) => return Err(LoadError::Io(e)),
        };
        let mut mended = Vec::new();
        let (settings, table) = read(&text, &mut mended)?;
        for note in mended {
            eprintln!("noido: settings {}: {note}", self.path.display());
        }
        Ok(Some((settings, text, table)))
    }

    /// Writes those of `settings` that differ from `base`, which is what they
    /// were before the reader changed them here, to the file as it is now:
    /// another noido may have saved others since. Gives all that the file
    /// holds after. What else is in it stays as it is written: keys and values
    /// that noido doesn't know, comments, the order. A setting it lacks is
    /// added. Where there is no file, all of `settings` is written; one that
    /// can't be read, or is another version's, is left alone.
    pub fn save_changes(
        &self,
        base: &Settings,
        settings: &Settings,
    ) -> Result<Settings, SaveError> {
        let (now, text) = match self.read().map_err(SaveError::Load)? {
            // The defaults of a missing file are nobody's choice.
            None => (*settings, File::from(settings).text()),
            Some((now, text, table)) => {
                let now = now.with_changes(base, settings);
                let change = (&File::from(base), &File::from(settings));
                (now, File::from(&now).text_in(&text, &table, change))
            }
        };
        text.and_then(|text| write_atomically(&self.path, &text))
            .map_err(SaveError::Write)?;
        Ok(now)
    }

    /// Writes the settings over whatever is in the file, which is replaced
    /// atomically.
    pub fn save(&self, settings: &Settings) -> io::Result<()> {
        write_atomically(&self.path, &File::from(settings).text()?)
    }
}

/// Whether there is no file, or no folder for it.
fn is_missing(error: &io::Error) -> bool {
    use io::ErrorKind::{NotADirectory, NotFound};
    matches!(error.kind(), NotFound | NotADirectory)
}

/// Replaces the file at `path` with `text` in one step, making its
/// directory if need be. A link stays one: the file it leads to is replaced.
fn write_atomically(path: &Path, text: &str) -> io::Result<()> {
    static WRITTEN: AtomicUsize = AtomicUsize::new(0);
    let path = &linked(path);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_owned();
    let nth = WRITTEN.fetch_add(1, Ordering::Relaxed);
    name.push(format!(".tmp-{}-{nth}", std::process::id()));
    let temp = path.with_file_name(name);
    let write = || {
        let mut file = fs::File::create(&temp)?;
        file.write_all(text.as_bytes())?;
        // On the disk before it takes the old one's place: a power cut
        // leaves one or the other, not an empty file.
        file.sync_data()?;
        fs::rename(&temp, path)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

/// Where `path` leads if it is a link, also to a file yet to be made.
fn linked(path: &Path) -> PathBuf {
    let to = || Some(path.parent()?.join(fs::read_link(path).ok()?));
    fs::canonicalize(path)
        .ok()
        .or_else(to)
        .unwrap_or_else(|| path.to_owned())
}

/// The settings `contents` holds, and all that it holds. A key whose value can't be used takes its
/// default and is noted in `mended`; syntax and another version are errors.
fn read(contents: &str, mended: &mut Vec<String>) -> Result<(Settings, toml::Table), LoadError> {
    let table: toml::Table =
        toml::from_str(contents).map_err(|e| LoadError::Syntax(e.to_string()))?;
    let version = match table.get("version") {
        None => VERSION,
        Some(toml::Value::Integer(version)) => u32::try_from(*version).map_err(|_| {
            LoadError::Syntax(format!("settings version {version} is out of range"))
        })?,
        Some(other) => {
            return Err(LoadError::Syntax(format!(
                "settings version must be a whole number, not {}",
                other.type_str()
            )));
        }
    };
    if version != VERSION {
        return Err(LoadError::Version(version));
    }
    let new_documents = match table.get("new_documents") {
        None => Defaults::default(),
        Some(toml::Value::Table(fields)) => new_documents(fields, mended),
        Some(other) => {
            note(mended, "new_documents", other, "a table", "the defaults");
            Defaults::default()
        }
    };
    let paper = text(&table, mended, "paper", paper_name(Paper::default()))
        .map(paper_from_name)
        .unwrap_or_default();
    let show_notes = boolean(&table, mended, "show_notes", true);
    let settings = Settings {
        new_documents,
        paper,
        show_notes,
    };
    Ok((settings, table))
}

/// [`Defaults`] from the `[new_documents]` table: loose where a hand edit may
/// go wrong, so an unknown zoom or a percentage out of range is mended, and a
/// key of the wrong type costs only itself.
fn new_documents(table: &toml::Table, mended: &mut Vec<String>) -> Defaults {
    let builtin = Defaults::default();
    let zoom = match text(table, mended, "zoom", zoom_name(builtin.zoom)) {
        None => builtin.zoom,
        Some("fit-width") => StartZoom::FitWidth,
        Some("fit-page") => StartZoom::FitPage,
        Some("fixed") => StartZoom::Fixed,
        Some(_) => builtin.zoom,
    };
    Defaults {
        zoom,
        zoom_percent: integer(table, mended, "zoom_percent", builtin.zoom_percent.into())
            .clamp(0, u32::MAX.into()) as u32,
        continuous: boolean(table, mended, "continuous", builtin.continuous),
        dual: boolean(table, mended, "dual", builtin.dual),
        odd_left: boolean(table, mended, "odd_left", builtin.odd_left),
        gapless: boolean(table, mended, "gapless", builtin.gapless),
        sidebar: boolean(table, mended, "sidebar", builtin.sidebar),
    }
    .clamped()
}

/// What `table` holds under `key` as text, or `None` when it is missing or
/// something else (noted in `mended`, with `default` as the word for it).
fn text<'a>(
    table: &'a toml::Table,
    mended: &mut Vec<String>,
    key: &str,
    default: &str,
) -> Option<&'a str> {
    match table.get(key) {
        None => None,
        Some(toml::Value::String(text)) => Some(text),
        Some(other) => {
            note(mended, key, other, "text", default);
            None
        }
    }
}

/// What `table` holds under `key` as a boolean, or `default` when it is
/// missing or something else (noted in `mended`).
fn boolean(table: &toml::Table, mended: &mut Vec<String>, key: &str, default: bool) -> bool {
    match table.get(key) {
        None => default,
        Some(toml::Value::Boolean(value)) => *value,
        Some(other) => {
            note(mended, key, other, "a boolean", on_off(default));
            default
        }
    }
}

/// What `table` holds under `key` as a whole number, or `default` when it is
/// missing or something else (noted in `mended`).
fn integer(table: &toml::Table, mended: &mut Vec<String>, key: &str, default: i64) -> i64 {
    match table.get(key) {
        None => default,
        Some(toml::Value::Integer(value)) => *value,
        Some(other) => {
            note(mended, key, other, "a whole number", default);
            default
        }
    }
}

/// Notes that `key` holds `found` where it should hold `expected`, and that
/// `used` is taken instead.
fn note(
    mended: &mut Vec<String>,
    key: &str,
    found: &toml::Value,
    expected: &str,
    used: impl std::fmt::Display,
) {
    mended.push(format!(
        "{key} must be {expected}, not {}; using {used}",
        found.type_str()
    ));
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// The TOML form the settings are written in.
#[derive(Serialize)]
struct File {
    version: u32,
    new_documents: NewDocuments,
    paper: String,
    show_notes: bool,
}

impl From<&Settings> for File {
    fn from(settings: &Settings) -> Self {
        Self {
            version: VERSION,
            new_documents: NewDocuments::from(&settings.new_documents),
            paper: paper_name(settings.paper).to_owned(),
            show_notes: settings.show_notes,
        }
    }
}

impl File {
    fn text(&self) -> io::Result<String> {
        toml::to_string(self).map_err(io::Error::other)
    }

    fn table(&self) -> io::Result<toml::Table> {
        toml::Table::try_from(self).map_err(io::Error::other)
    }

    /// `text`, which holds `table`, with those of these settings in it that
    /// differ between `from` and `to`, or that it lacks.
    fn text_in(
        &self,
        text: &str,
        table: &toml::Table,
        (from, to): (&Self, &Self),
    ) -> io::Result<String> {
        let mut now = table.clone();
        put(&mut now, self.table()?, &from.table()?, &to.table()?);
        text::carry(text, table, &now).map_err(io::Error::other)
    }
}

/// Puts those of `own` in `now` that differ between `from` and `to`, or that
/// it lacks.
fn put(now: &mut toml::Table, own: toml::Table, from: &toml::Table, to: &toml::Table) {
    use toml::Value::Table;
    for (key, value) in own {
        let (was, is) = (from.get(&key), to.get(&key));
        match (now.get_mut(&key), value, was, is) {
            // Beside what else is there.
            (Some(Table(now)), Table(own), Some(Table(from)), Some(Table(to))) => {
                put(now, own, from, to);
            }
            (Some(_), ..) if was == is => {}
            (_, value, ..) => {
                now.insert(key, value);
            }
        }
    }
}

fn paper_name(paper: Paper) -> &'static str {
    match paper {
        Paper::White => "white",
        Paper::Sepia => "sepia",
        Paper::Bisque => "bisque",
        Paper::Sand => "sand",
        Paper::Grey => "grey",
        Paper::DarkGrey => "dark-grey",
        Paper::DarkerGrey => "darker-grey",
    }
}

fn zoom_name(zoom: StartZoom) -> &'static str {
    match zoom {
        StartZoom::FitWidth => "fit-width",
        StartZoom::FitPage => "fit-page",
        StartZoom::Fixed => "fixed",
    }
}

/// Unknown or missing is white.
fn paper_from_name(name: &str) -> Paper {
    Paper::ALL
        .into_iter()
        .find(|&paper| paper_name(paper) == name)
        .unwrap_or_default()
}

/// The TOML form [`Defaults`] is written in.
#[derive(Serialize)]
struct NewDocuments {
    zoom: String,
    zoom_percent: i64,
    continuous: bool,
    dual: bool,
    odd_left: bool,
    gapless: bool,
    sidebar: bool,
}

impl From<&Defaults> for NewDocuments {
    fn from(defaults: &Defaults) -> Self {
        Self {
            zoom: zoom_name(defaults.zoom).to_owned(),
            zoom_percent: defaults.zoom_percent.into(),
            continuous: defaults.continuous,
            dual: defaults.dual,
            odd_left: defaults.odd_left,
            gapless: defaults.gapless,
            sidebar: defaults.sidebar,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use noido_core::{Defaults, Paper, StartZoom};

    use super::*;

    fn file(dir: &tempfile::TempDir) -> SettingsFile {
        SettingsFile::at(dir.path())
    }

    fn write(dir: &tempfile::TempDir, text: &str) {
        fs::write(dir.path().join("settings.toml"), text).unwrap();
    }

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(file(&dir).load().unwrap(), Settings::default());
    }

    #[test]
    fn round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            new_documents: Defaults {
                zoom: StartZoom::Fixed,
                zoom_percent: 150,
                continuous: false,
                dual: true,
                odd_left: false,
                gapless: true,
                sidebar: true,
            },
            paper: Paper::Sepia,
            show_notes: false,
        };
        file(&dir).save(&settings).unwrap();
        assert_eq!(file(&dir).load().unwrap(), settings);
    }

    /// Every field with a value other than the default.
    fn all_changed() -> Settings {
        Settings {
            new_documents: Defaults {
                zoom: StartZoom::Fixed,
                zoom_percent: 150,
                continuous: false,
                dual: true,
                odd_left: false,
                gapless: true,
                sidebar: true,
            },
            paper: Paper::Sepia,
            show_notes: false,
        }
    }

    #[test]
    fn each_noido_saves_only_what_it_changed() {
        type Change = fn(&mut Settings, &Settings);
        let changes: [Change; 9] = [
            |s, to| s.new_documents.zoom = to.new_documents.zoom,
            |s, to| s.new_documents.zoom_percent = to.new_documents.zoom_percent,
            |s, to| s.new_documents.continuous = to.new_documents.continuous,
            |s, to| s.new_documents.dual = to.new_documents.dual,
            |s, to| s.new_documents.odd_left = to.new_documents.odd_left,
            |s, to| s.new_documents.gapless = to.new_documents.gapless,
            |s, to| s.new_documents.sidebar = to.new_documents.sidebar,
            |s, to| s.paper = to.paper,
            |s, to| s.show_notes = to.show_notes,
        ];
        let base = Settings::default();
        let all = all_changed();
        for (i, change) in changes.iter().enumerate() {
            let dir = tempfile::tempdir().unwrap();
            // The other one changed all the others.
            let mut other = all;
            change(&mut other, &base);
            file(&dir).save(&other).unwrap();
            let mut own = base;
            change(&mut own, &all);
            assert_ne!(own, base, "{i}");
            assert_eq!(file(&dir).save_changes(&base, &own).unwrap(), all, "{i}");
            assert_eq!(file(&dir).load().unwrap(), all, "{i}");
        }
    }

    #[test]
    fn of_two_changes_of_one_setting_the_one_saved_last_counts() {
        let dir = tempfile::tempdir().unwrap();
        let on = |paper| Settings {
            paper,
            ..Settings::default()
        };
        file(&dir).save(&on(Paper::Sepia)).unwrap();
        let saved = file(&dir).save_changes(&on(Paper::White), &on(Paper::Grey));
        assert_eq!(saved.unwrap(), on(Paper::Grey));
        assert_eq!(file(&dir).load().unwrap(), on(Paper::Grey));
    }

    /// There is nothing of another noido's in it: all that this one has is
    /// written.
    #[test]
    fn changes_are_saved_with_all_the_rest_where_there_is_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let base = Settings {
            show_notes: true,
            ..all_changed()
        };
        let saved = file(&dir).save_changes(&base, &all_changed()).unwrap();
        assert_eq!(saved, all_changed());
        assert_eq!(file(&dir).load().unwrap(), all_changed());
    }

    /// It is no damaged file: it holds the defaults, as one without a
    /// setting does for that.
    #[test]
    fn an_empty_file_holds_the_defaults_and_takes_changes() {
        for text in ["", "# Mine.\n"] {
            let after = with_gapless_on(text);
            assert!(after.contains("gapless = true"), "{after}");
            assert!(after.contains(text), "{after}");
        }
    }

    #[test]
    fn changes_are_not_saved_over_a_file_that_cannot_be_read() {
        for bytes in [&b"paper = \"sepia"[..], b"paper = \"\xff\"\n"] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(file(&dir).path(), bytes).unwrap();
            let error = file(&dir).save_changes(&Settings::default(), &all_changed());
            assert!(matches!(error, Err(SaveError::Load(_))), "{error:?}");
            assert_eq!(fs::read(file(&dir).path()).unwrap(), bytes);
        }
    }

    #[cfg(unix)]
    #[test]
    fn changes_are_not_saved_over_a_file_without_permission_to_read_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        write(&dir, "paper = \"sepia\"\n");
        let mode = |mode| {
            let mode = fs::Permissions::from_mode(mode);
            fs::set_permissions(file(&dir).path(), mode).unwrap();
        };
        mode(0o200);
        if fs::read(file(&dir).path()).is_ok() {
            // Root may read anything.
            return;
        }
        let error = file(&dir).save_changes(&Settings::default(), &all_changed());
        assert!(
            matches!(error, Err(SaveError::Load(LoadError::Io(_)))),
            "{error:?}"
        );
        mode(0o600);
        let text = fs::read_to_string(file(&dir).path()).unwrap();
        assert_eq!(text, "paper = \"sepia\"\n");
    }

    /// The file after Gapless mode was switched on, where it held `text`.
    fn with_gapless_on(text: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        write(&dir, text);
        let base = file(&dir).load().unwrap();
        let mut settings = base;
        settings.new_documents.gapless = true;
        let saved = file(&dir).save_changes(&base, &settings).unwrap();
        assert_eq!(saved, settings);
        assert_eq!(file(&dir).load().unwrap(), settings);
        fs::read_to_string(file(&dir).path()).unwrap()
    }

    #[test]
    fn a_change_leaves_the_rest_of_the_file_as_it_was() {
        let text = |gapless| {
            format!(
                "# Mine.\n\
                 show_notes = false # not now\n\
                 later = {{ a = 1, b = [2, 3] }}\n\
                 version = 1\n\
                 paper = 'sepia'\n\
                 \n\
                 [new_documents]\n\
                 # As a book.\n\
                 dual = true\n\
                 zoom_percent = 1_50   # wide\n\
                 zoom = \"fixed\"\n\
                 gapless = {gapless} # no gaps\n\
                 from_a_newer_noido = 1979-05-27\n\
                 continuous = true\n\
                 odd_left = true\n\
                 sidebar = false\n\
                 \n\
                 [another.table]\n\
                 x = 1.50\n\
                 # The end.\n"
            )
        };
        assert_eq!(with_gapless_on(&text(false)), text(true));
    }

    /// It may be a newer noido's, which knows a paper that this one doesn't.
    #[test]
    fn a_value_that_cannot_be_used_stays_until_it_is_changed() {
        let text = "version = 1\n\
                    paper = \"mint\" # my paper\n\
                    show_notes = \"some\" # a few\n\n\
                    [new_documents]\n\
                    zoom_percent = 9999 # large\n\
                    zoom = \"huge\"\n";
        let after = with_gapless_on(text);
        for line in text.lines() {
            assert!(after.lines().any(|l| l == line), "{line}: {after}");
        }
        let dir = tempfile::tempdir().unwrap();
        write(&dir, &after);
        let base = file(&dir).load().unwrap();
        let mut settings = base;
        settings.paper = Paper::Grey;
        settings.new_documents.zoom_percent = 150;
        let saved = file(&dir).save_changes(&base, &settings).unwrap();
        assert_eq!(saved, settings);
        assert_eq!(file(&dir).load().unwrap(), settings);
        let after = fs::read_to_string(file(&dir).path()).unwrap();
        for line in [
            "paper = \"grey\" # my paper",
            "zoom_percent = 150 # large",
            "zoom = \"huge\"",
            "show_notes = \"some\" # a few",
        ] {
            assert!(after.lines().any(|l| l == line), "{line}: {after}");
        }
    }

    /// What is added for a setting that the file lacks is what it reads as.
    #[test]
    fn a_missing_setting_is_added_as_it_was_read() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir, "[new_documents]\nzoom = \"fixed\"\n");
        let base = Settings {
            show_notes: true,
            ..all_changed()
        };
        let saved = file(&dir).save_changes(&base, &all_changed()).unwrap();
        let mut expected = Settings {
            show_notes: false,
            ..Settings::default()
        };
        expected.new_documents.zoom = StartZoom::Fixed;
        assert_eq!(saved, expected);
        assert_eq!(file(&dir).load().unwrap(), expected);
        let text = fs::read_to_string(file(&dir).path()).unwrap();
        assert!(text.contains("dual = false") && text.contains("version = 1"));
    }

    #[test]
    fn the_settings_are_saved_however_new_documents_is_written() {
        for text in [
            "later = 1\n",
            "later = 1\nnew_documents = { dual = true, later = 2 }\n",
            "later = 1\nnew_documents.dual = true\nnew_documents.later = 2\n",
            "later = 1\nnew_documents = \"x\" # what\npaper = \"sepia\"\n",
            "later = 1\r\n[new_documents]\r\ndual = true # two\r\n",
        ] {
            let after = with_gapless_on(text);
            let table: toml::Table = toml::from_str(&after).unwrap();
            assert_eq!(table["later"].as_integer(), Some(1), "{after}");
            if text.contains("later = 2") {
                let kept = &table["new_documents"]["later"];
                assert_eq!(kept.as_integer(), Some(2), "{after}");
            }
            for comment in ["# what", "# two"] {
                assert_eq!(after.contains(comment), text.contains(comment), "{after}");
            }
        }
    }

    /// Replace is for another version's file: nothing of it is known.
    #[test]
    fn a_file_saved_over_keeps_nothing() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir, "version = 2\nlater = 1 # mine\n");
        file(&dir).save(&all_changed()).unwrap();
        let text = fs::read_to_string(file(&dir).path()).unwrap();
        assert!(!text.contains("later") && !text.contains('#'), "{text}");
        assert_eq!(file(&dir).load().unwrap(), all_changed());
    }

    #[test]
    fn changes_are_not_saved_over_another_versions_file() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir, "version = 2\n");
        let error = file(&dir).save_changes(&Settings::default(), &all_changed());
        assert!(
            matches!(error, Err(SaveError::Load(LoadError::Version(2)))),
            "{error:?}"
        );
        let text = fs::read_to_string(file(&dir).path()).unwrap();
        assert_eq!(text, "version = 2\n");
    }

    #[test]
    fn missing_gapless_is_off() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir, "version = 1\n[new_documents]\ndual = true\n");
        assert!(!file(&dir).load().unwrap().new_documents.gapless);
    }

    #[test]
    fn gapless_is_written_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            new_documents: Defaults {
                gapless: true,
                ..Defaults::default()
            },
            ..Settings::default()
        };
        file(&dir).save(&settings).unwrap();
        let text = fs::read_to_string(file(&dir).path()).unwrap();
        assert!(text.contains("gapless = true"), "{text}");
    }

    #[test]
    fn missing_fields_take_defaults() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir, "version = 1\n[new_documents]\ndual = true\n");
        let expected = Defaults {
            dual: true,
            ..Defaults::default()
        };
        assert_eq!(file(&dir).load().unwrap().new_documents, expected);
    }

    #[test]
    fn out_of_range_percentage_is_clamped() {
        let dir = tempfile::tempdir().unwrap();
        for (written, read) in [("0", 10), ("-5", 10), ("9999", 400)] {
            write(
                &dir,
                &format!("[new_documents]\nzoom_percent = {written}\n"),
            );
            let loaded = file(&dir).load().unwrap().new_documents;
            assert_eq!(loaded.zoom_percent, read, "{written}");
        }
    }

    #[test]
    fn unknown_zoom_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir, "[new_documents]\nzoom = \"huge\"\ndual = true\n");
        let loaded = file(&dir).load().unwrap().new_documents;
        assert_eq!(loaded.zoom, StartZoom::FitWidth);
        assert!(loaded.dual);
    }

    #[test]
    fn bad_toml_is_a_syntax_error() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir, "not toml [");
        let error = file(&dir).load().unwrap_err();
        assert!(matches!(error, LoadError::Syntax(_)), "{error:?}");
        let text = fs::read_to_string(dir.path().join("settings.toml")).unwrap();
        assert_eq!(text, "not toml [");
    }

    #[test]
    fn an_unreadable_file_is_an_io_error() {
        let dir = tempfile::tempdir().unwrap();
        // A directory where the file should be: the read fails.
        fs::create_dir(dir.path().join("settings.toml")).unwrap();
        let error = file(&dir).load().unwrap_err();
        assert!(matches!(error, LoadError::Io(_)), "{error:?}");
        assert!(
            std::error::Error::source(&error).is_some(),
            "the io error is lost"
        );
    }

    #[test]
    fn a_wrong_typed_percentage_costs_only_its_own_field() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir,
            "version = 1\n[new_documents]\nzoom = \"fixed\"\nzoom_percent = 150.0\ndual = true\n",
        );
        let loaded = file(&dir).load().unwrap().new_documents;
        assert_eq!(loaded.zoom, StartZoom::Fixed);
        assert_eq!(loaded.zoom_percent, Defaults::default().zoom_percent);
        assert!(loaded.dual);
    }

    #[test]
    fn a_wrong_typed_flag_costs_only_its_own_field() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir,
            "version = 1\npaper = \"sepia\"\n[new_documents]\ncontinuous = \"off\"\ngapless = true\n",
        );
        let loaded = file(&dir).load().unwrap();
        // The built-in default, not `bool::default()`.
        assert!(loaded.new_documents.continuous);
        assert!(loaded.new_documents.gapless);
        assert_eq!(loaded.paper, Paper::Sepia);
    }

    #[test]
    fn a_mistyped_field_is_rewritten_when_saved() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir,
            "version = 1\n[new_documents]\nzoom = \"fixed\"\nzoom_percent = 150\ngapless = true\nodd_left = \"yes\"\n",
        );
        let loaded = file(&dir).load().unwrap();
        // The bad key costs only itself: the rest of the file is kept, and
        // the fallback is the built-in default (`odd_left` is on), not zero.
        assert_eq!(loaded.new_documents.zoom, StartZoom::Fixed);
        assert_eq!(loaded.new_documents.zoom_percent, 150);
        assert!(loaded.new_documents.gapless);
        assert!(loaded.new_documents.odd_left);

        file(&dir).save(&loaded).unwrap();
        let text = fs::read_to_string(file(&dir).path()).unwrap();
        assert!(text.contains("zoom = \"fixed\""), "{text}");
        assert!(text.contains("zoom_percent = 150"), "{text}");
        assert!(text.contains("gapless = true"), "{text}");
        assert!(text.contains("odd_left = true"), "{text}");
        assert!(!text.contains("yes"), "{text}");
        assert_eq!(file(&dir).load().unwrap(), loaded);
    }

    #[test]
    fn new_documents_that_is_not_a_table_costs_only_the_table() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir,
            "version = 1\nnew_documents = \"x\"\npaper = \"sepia\"\n",
        );
        let loaded = file(&dir).load().unwrap();
        assert_eq!(loaded.new_documents, Defaults::default());
        assert_eq!(loaded.paper, Paper::Sepia);
    }

    #[test]
    fn show_notes_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            show_notes: false,
            ..Settings::default()
        };
        file(&dir).save(&settings).unwrap();
        assert_eq!(file(&dir).load().unwrap(), settings);
    }

    #[test]
    fn a_file_without_show_notes_shows_them() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir, "version = 1\npaper = \"sepia\"\n");
        assert!(file(&dir).load().unwrap().show_notes);
        assert!(Settings::default().show_notes);
    }

    #[test]
    fn a_wrong_typed_show_notes_is_on_and_noted() {
        let mut mended = Vec::new();
        let (settings, _) = read("version = 1\nshow_notes = \"x\"\n", &mut mended).unwrap();
        assert!(settings.show_notes);
        assert!(
            mended.iter().any(|note| note.contains("show_notes")),
            "{mended:?}"
        );
    }

    #[test]
    fn a_wrong_typed_paper_is_white() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir, "version = 1\npaper = 3\n");
        assert_eq!(file(&dir).load().unwrap().paper, Paper::White);
    }

    #[test]
    fn a_wrong_typed_version_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir, "version = \"1\"\n");
        let error = file(&dir).load().unwrap_err();
        assert!(matches!(error, LoadError::Syntax(_)), "{error:?}");
    }

    #[test]
    fn another_version_is_a_version_error() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir, "version = 2\n");
        let error = file(&dir).load().unwrap_err();
        assert!(matches!(error, LoadError::Version(2)), "{error:?}");
        let message = error.to_string();
        assert!(message.contains("version 2"), "{message}");
    }

    #[test]
    fn an_ignored_key_is_noted_with_the_value_used() {
        let mut mended = Vec::new();
        let (settings, _) = read(
            "version = 1\n[new_documents]\nzoom = 3\nzoom_percent = 150.0\n",
            &mut mended,
        )
        .unwrap();
        assert_eq!(mended.len(), 2, "{mended:?}");
        assert!(
            mended
                .iter()
                .any(|note| note.contains("zoom must be") && note.contains("fit-width")),
            "{mended:?}"
        );
        assert!(
            mended
                .iter()
                .any(|note| note.contains("zoom_percent must be") && note.contains("100")),
            "{mended:?}"
        );
        assert_eq!(settings.new_documents.zoom, StartZoom::FitWidth);
        assert_eq!(settings.new_documents.zoom_percent, 100);
    }

    #[test]
    fn every_ignored_key_is_noted_once() {
        let mut mended = Vec::new();
        read(
            "version = 1\npaper = 3\n[new_documents]\nzoom_percent = 150.0\ndual = \"yes\"\n",
            &mut mended,
        )
        .unwrap();
        assert_eq!(mended.len(), 3, "{mended:?}");
    }

    #[test]
    fn save_creates_directory_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("a").join("noido");
        SettingsFile::at(&nested)
            .save(&Settings::default())
            .unwrap();
        let names: Vec<_> = fs::read_dir(&nested)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, vec!["settings.toml"]);
    }

    #[test]
    fn file_names_its_version() {
        let dir = tempfile::tempdir().unwrap();
        file(&dir).save(&Settings::default()).unwrap();
        let text = fs::read_to_string(file(&dir).path()).unwrap();
        assert!(text.contains("version = 1"), "{text}");
        assert!(text.contains("zoom = \"fit-width\""), "{text}");
    }

    #[test]
    fn every_paper_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        for paper in Paper::ALL {
            let settings = Settings {
                paper,
                ..Settings::default()
            };
            file(&dir).save(&settings).unwrap();
            assert_eq!(file(&dir).load().unwrap().paper, paper);
        }
    }

    #[test]
    fn each_paper_is_written_by_its_stable_name() {
        let dir = tempfile::tempdir().unwrap();
        // These names are in users' files: renaming one resets that user's
        // paper to white, so each is pinned here, not derived from the enum.
        let names = [
            (Paper::White, "white"),
            (Paper::Sepia, "sepia"),
            (Paper::Bisque, "bisque"),
            (Paper::Sand, "sand"),
            (Paper::Grey, "grey"),
            (Paper::DarkGrey, "dark-grey"),
            (Paper::DarkerGrey, "darker-grey"),
        ];
        for (paper, name) in names {
            let settings = Settings {
                paper,
                ..Settings::default()
            };
            file(&dir).save(&settings).unwrap();
            let text = fs::read_to_string(file(&dir).path()).unwrap();
            assert!(
                text.contains(&format!("paper = \"{name}\"")),
                "{paper:?}: {text}"
            );
        }
    }

    #[test]
    fn missing_or_unknown_paper_is_white() {
        let dir = tempfile::tempdir().unwrap();
        for text in ["version = 1\n", "paper = \"purple\"\n"] {
            write(&dir, text);
            assert_eq!(file(&dir).load().unwrap().paper, Paper::White, "{text}");
        }
    }
}

#[cfg(test)]
mod dir_tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use super::config_dir;

    fn fallback() -> Option<PathBuf> {
        Some(PathBuf::from("/fallback"))
    }

    #[test]
    fn an_absolute_value_gives_noido_under_it() {
        let dir = config_dir(Some(OsString::from("/scratch/config")), fallback);
        assert_eq!(dir, Some(PathBuf::from("/scratch/config/noido")));
    }

    #[test]
    fn unset_empty_or_relative_values_use_the_fallback() {
        for value in [None, Some(""), Some("config"), Some("./config")] {
            let dir = config_dir(value.map(OsString::from), fallback);
            assert_eq!(dir, Some(PathBuf::from("/fallback")), "{value:?}");
        }
    }

    #[test]
    fn the_fallback_is_not_asked_for_when_the_value_is_used() {
        let dir = config_dir(Some(OsString::from("/c")), || panic!("asked"));
        assert_eq!(dir, Some(PathBuf::from("/c/noido")));
    }
}
