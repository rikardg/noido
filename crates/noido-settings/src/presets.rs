//! The reader's typeset presets, in `presets.toml` beside the settings: a
//! file of its own, as an older noido that saves `settings.toml` drops what
//! it doesn't know. Its comments and order stay when it is changed.

use std::fs;
use std::hash::{BuildHasher, RandomState};
use std::io;
use std::path::{Path, PathBuf};

use noido_core::{Preset, PresetId, Presets, TextKind, Typography};
use toml::{Table, Value};

use crate::{LoadError, default_dir, text, write_atomically};

const VERSION: u32 = 1;
const FILE_NAME: &str = "presets.toml";

/// The presets file.
#[derive(Clone, Debug)]
pub struct PresetsFile {
    path: PathBuf,
}

/// One thing the reader changed.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// A new preset.
    Add(Preset),
    /// A preset the reader changed from `old` to `new`, both with its id.
    /// Only what differs is changed: another noido may have changed the
    /// rest of it since, or deleted it, and then it stays deleted.
    Edit {
        old: Preset,
        new: Preset,
    },
    Delete(PresetId),
    Default(TextKind, PresetId),
}

impl Change {
    /// Makes the change in `presets`, as [`PresetsFile::save`] does in the
    /// file.
    pub fn apply(&self, presets: &mut Presets) {
        match self {
            Self::Edit { old, new } => {
                let Some(now) = presets.get(&new.id) else {
                    return;
                };
                let mut row = row_of(now);
                edit(old, new, &mut row);
                let row = Value::Table(row);
                let name = row.get("name").and_then(Value::as_str);
                presets.rename(&new.id, name.unwrap_or(&new.name));
                presets.change(&new.id, typography(&row));
            }
            Self::Add(preset) => {
                presets.add(preset.id.clone(), &preset.name, preset.typography.clone());
            }
            Self::Delete(id) => presets.delete(id),
            Self::Default(kind, id) => presets.set_default(*kind, id.clone()),
        }
    }
}

/// Why a change isn't in the file.
#[derive(Debug)]
pub enum SaveError {
    /// What is there can't be read, so it isn't written over.
    Load(LoadError),
    Write(io::Error),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load(error) => error.fmt(f),
            Self::Write(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for SaveError {}

/// An id for a new preset, which none has had before.
pub fn fresh_id() -> PresetId {
    PresetId(format!("{:016x}", RandomState::new().hash_one(())))
}

impl PresetsFile {
    /// `presets.toml` in `dir`.
    pub fn at(dir: &Path) -> Self {
        Self {
            path: dir.join(FILE_NAME),
        }
    }

    /// In the directory of [`crate::SettingsFile::open_default`].
    pub fn open_default() -> Option<Self> {
        Some(Self::at(&default_dir()?))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The presets: only the built-in ones without a file. A value that
    /// is missing or can't be used is A4's; a row without an id or a name is
    /// left alone. A file that isn't noido's presets, or is another
    /// version's, is an error.
    pub fn load(&self) -> Result<Presets, LoadError> {
        Ok(presets(&self.read()?.1))
    }

    /// Makes `change` in the file as it is now, which another noido may
    /// have written since it was loaded, and gives the presets it then
    /// holds. What else is in it stays as it is written.
    pub fn save(&self, change: &Change) -> Result<Presets, SaveError> {
        let (text, old) = self.read().map_err(SaveError::Load)?;
        let mut table = old.clone();
        table.insert("version".to_owned(), VERSION.into());
        let mut now = presets(&table);
        change.apply(&mut now);
        make(change, &mut table);
        settle(&now, change, &mut table);
        text::carry(&text, &old, &table)
            .map_err(io::Error::other)
            .and_then(|text| write_atomically(&self.path, &text))
            .map_err(SaveError::Write)?;
        Ok(presets(&table))
    }

    /// Writes `presets` over whatever is in the file.
    pub fn replace(&self, presets: &Presets) -> io::Result<()> {
        let mut table = Table::new();
        table.insert("version".to_owned(), VERSION.into());
        for kind in KINDS {
            let id = presets.default_for(kind).clone();
            make(&Change::Default(kind, id), &mut table);
        }
        for preset in presets.all().filter(|preset| !preset.id.is_built_in()) {
            make(&Change::Add(preset.clone()), &mut table);
        }
        let text = toml::to_string(&table).map_err(io::Error::other)?;
        write_atomically(&self.path, &text)
    }

    /// The file as TOML that this noido may write to, as text and read; both
    /// empty without one.
    fn read(&self) -> Result<(String, Table), LoadError> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Default::default()),
            // Not text, so not noido's.
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                return Err(LoadError::Syntax(e.to_string()));
            }
            Err(e) => return Err(LoadError::Io(e)),
        };
        let table: Table = toml::from_str(&text).map_err(|e| LoadError::Syntax(e.to_string()))?;
        let version = table
            .get("version")
            .map_or(Some(VERSION), |v| u32::try_from(v.as_integer()?).ok())
            .ok_or_else(|| LoadError::Syntax("version is not a version number".to_owned()))?;
        if version != VERSION {
            return Err(LoadError::Syntax(format!(
                "the presets file is version {version}, but this noido reads version {VERSION}"
            )));
        }
        if table.get("presets").is_some_and(|v| !v.is_array()) {
            return Err(LoadError::Syntax("presets is not a list".to_owned()));
        }
        if table.get("defaults").is_some_and(|v| !v.is_table()) {
            return Err(LoadError::Syntax("defaults is not a table".to_owned()));
        }
        Ok((text, table))
    }
}

const KINDS: [TextKind; 2] = [TextKind::Epub, TextKind::Markdown];

fn kind_name(kind: TextKind) -> &'static str {
    match kind {
        TextKind::Epub => "epub",
        TextKind::Markdown => "markdown",
    }
}

/// Whether `row` is that of the preset `id`.
fn is_of(row: &Value, id: &PresetId) -> bool {
    row.get("id").and_then(Value::as_str) == Some(&*id.0)
}

/// The presets `table` holds.
fn presets(table: &Table) -> Presets {
    let mut presets = Presets::default();
    let rows = table.get("presets").and_then(Value::as_array);
    for row in rows.into_iter().flatten() {
        let text = |key| row.get(key).and_then(Value::as_str);
        // An id there is already isn't added again: a built-in one, or the
        // second of two alike.
        if let (Some(id), Some(name)) = (text("id"), text("name")) {
            presets.add(PresetId(id.to_owned()), name, typography(row));
        }
    }
    for kind in KINDS {
        let id = table
            .get("defaults")
            .and_then(|defaults| defaults.get(kind_name(kind))?.as_str());
        if let Some(id) = id {
            presets.set_default(kind, PresetId(id.to_owned()));
        }
    }
    presets
}

fn typography(row: &Value) -> Typography {
    let sound = Typography::a4();
    let number = |key, sound| match row.get(key) {
        Some(Value::Float(value)) => *value,
        Some(Value::Integer(value)) => *value as f64,
        _ => sound,
    };
    let text = |key, sound: String| match row.get(key) {
        Some(Value::String(value)) => value.clone(),
        _ => sound,
    };
    Typography {
        width: number("width", sound.width),
        height: number("height", sound.height),
        top: number("top", sound.top),
        bottom: number("bottom", sound.bottom),
        left: number("left", sound.left),
        right: number("right", sound.right),
        text: text("text", sound.text),
        headings: text("headings", sound.headings),
        size: number("size", sound.size),
        leading: number("leading", sound.leading),
    }
}

/// Makes `change` in `table`, which has passed [`PresetsFile::read`].
fn make(change: &Change, table: &mut Table) {
    match change {
        // The built-in ones are not in the file.
        Change::Add(preset) if preset.id.is_built_in() => {}
        Change::Add(preset) => {
            let rows = table
                .entry("presets")
                .or_insert_with(|| Value::Array(Vec::new()));
            let Value::Array(rows) = rows else { return };
            if !rows.iter().any(|row| is_of(row, &preset.id)) {
                rows.push(Value::Table(row_of(preset)));
            }
        }
        Change::Edit { old, new } => {
            let rows = table.get_mut("presets").and_then(Value::as_array_mut);
            let row = rows
                .into_iter()
                .flatten()
                .find(|row| is_of(row, &new.id))
                .and_then(Value::as_table_mut);
            if let Some(row) = row {
                edit(old, new, row);
            }
        }
        Change::Delete(id) => {
            if let Some(Value::Array(rows)) = table.get_mut("presets") {
                rows.retain(|row| !is_of(row, id));
            }
            if let Some(Value::Table(defaults)) = table.get_mut("defaults") {
                for kind in KINDS {
                    if defaults.get(kind_name(kind)).and_then(Value::as_str) == Some(&*id.0) {
                        defaults.remove(kind_name(kind));
                    }
                }
            }
        }
        Change::Default(kind, id) => {
            let defaults = table
                .entry("defaults")
                .or_insert_with(|| Value::Table(Table::new()));
            if let Value::Table(defaults) = defaults {
                defaults.insert(kind_name(*kind).to_owned(), id.0.clone().into());
            }
        }
    }
}

/// Writes in `table` what is otherwise worked out at each read, from what
/// else is there: the names of `now`, as one of two alike has a number only
/// while the other is there; and the numbers of the preset that `change`
/// edits, as one out of range beside a new one would change that too.
fn settle(now: &Presets, change: &Change, table: &mut Table) {
    let edited = match change {
        Change::Edit { new, .. } => Some(&new.id),
        _ => None,
    };
    let Some(Value::Array(rows)) = table.get_mut("presets") else {
        return;
    };
    for preset in now.all().filter(|preset| !preset.id.is_built_in()) {
        // As the read does, by the first row with both an id and a name.
        let row = rows
            .iter_mut()
            .filter(|row| is_of(row, &preset.id))
            .find(|row| row.get("name").is_some_and(Value::is_str));
        let Some(row) = row else { continue };
        let read = Preset {
            typography: typography(row),
            ..preset.clone()
        };
        let Value::Table(row) = row else { continue };
        row.insert("name".to_owned(), preset.name.clone().into());
        if edited == Some(&preset.id) {
            let read = row_of(&read);
            for (key, value) in row_of(preset) {
                if value.is_float() && read.get(&key) != Some(&value) {
                    row.insert(key, value);
                }
            }
        }
    }
}

/// Puts in `row` what differs between `old` and `new`.
fn edit(old: &Preset, new: &Preset, row: &mut Table) {
    let old = row_of(old);
    for (key, value) in row_of(new) {
        if old.get(&key) != Some(&value) {
            row.insert(key, value);
        }
    }
}

fn row_of(preset: &Preset) -> Table {
    let mut row = Table::new();
    let Typography {
        width,
        height,
        top,
        bottom,
        left,
        right,
        text,
        headings,
        size,
        leading,
    } = &preset.typography;
    for (key, value) in [("id", &preset.id.0), ("name", &preset.name)] {
        row.insert(key.to_owned(), value.clone().into());
    }
    for (key, value) in [
        ("width", width),
        ("height", height),
        ("top", top),
        ("bottom", bottom),
        ("left", left),
        ("right", right),
        ("size", size),
        ("leading", leading),
    ] {
        row.insert(key.to_owned(), (*value).into());
    }
    for (key, value) in [("text", text), ("headings", headings)] {
        row.insert(key.to_owned(), value.clone().into());
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_applied_is_the_change_saved() {
        let dir = dir();
        let file = PresetsFile::at(dir.path());
        let mut applied = Presets::default();
        let preset = |id: &str, name: &str, size| Preset {
            id: PresetId(id.to_owned()),
            name: name.to_owned(),
            typography: Typography {
                size,
                ..Typography::a4()
            },
        };
        let x = || PresetId("x".to_owned());
        for change in [
            Change::Add(preset("x", "One", 13.0)),
            Change::Add(preset("y", "Two", 12.0)),
            edit(preset("x", "One", 13.0), preset("x", "Uno", 10.0)),
            // From an older copy: its size is not what was changed.
            edit(preset("x", "One", 13.0), preset("x", "Ein", 13.0)),
            edit(preset("gone", "Gone", 13.0), preset("gone", "Back", 9.0)),
            Change::Add(preset("a4", "Not A4", 9.0)),
            Change::Default(TextKind::Epub, x()),
            Change::Default(TextKind::Markdown, PresetId::pocketbook()),
            Change::Delete(x()),
        ] {
            change.apply(&mut applied);
            assert_eq!(file.save(&change).unwrap(), applied, "{change:?}");
        }
    }

    fn edit(old: Preset, new: Preset) -> Change {
        Change::Edit { old, new }
    }

    fn dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn write(dir: &tempfile::TempDir, text: &str) {
        fs::write(dir.path().join(FILE_NAME), text).unwrap();
    }

    fn text(dir: &tempfile::TempDir) -> String {
        fs::read_to_string(dir.path().join(FILE_NAME)).unwrap()
    }

    fn id(name: &str) -> PresetId {
        PresetId(name.to_owned())
    }

    fn mine(of: &str, name: &str) -> Preset {
        Preset {
            id: id(of),
            name: name.to_owned(),
            typography: Typography {
                headings: "Alegreya Sans".to_owned(),
                size: 13.0,
                ..Typography::a4()
            },
        }
    }

    #[test]
    fn missing_file_gives_the_built_in_presets() {
        let file = PresetsFile::at(dir().path());
        assert_eq!(file.load().unwrap(), Presets::default());
    }

    #[test]
    fn round_trip() {
        let dir = dir();
        let file = PresetsFile::at(&dir.path().join("made for it"));
        file.save(&Change::Add(mine("x", "Mine"))).unwrap();
        let saved = file
            .save(&Change::Default(TextKind::Epub, id("x")))
            .unwrap();
        assert_eq!(saved, file.load().unwrap());
        assert_eq!(saved.get(&id("x")), Some(&mine("x", "Mine")));
        assert_eq!(saved.default_for(TextKind::Epub), &id("x"));
        assert_eq!(saved.default_for(TextKind::Markdown), &id("a4"));
        let saved = file
            .save(&edit(mine("x", "Mine"), mine("x", "Ours")))
            .unwrap();
        assert_eq!(saved.get(&id("x")), Some(&mine("x", "Ours")));
        assert_eq!(saved.all().count(), 3);
        file.save(&Change::Delete(id("x"))).unwrap();
        assert_eq!(file.load().unwrap(), Presets::default());
    }

    #[test]
    fn a_copy_of_pocketbook_comes_back_to_the_bit() {
        let dir = dir();
        let file = PresetsFile::at(dir.path());
        let copy = Preset {
            typography: Typography::pocketbook(),
            ..mine("x", "Copy")
        };
        file.save(&Change::Add(copy.clone())).unwrap();
        assert_eq!(file.load().unwrap().get(&copy.id), Some(&copy));
    }

    #[test]
    fn two_writers_keep_each_others_presets() {
        let dir = dir();
        let (one, other) = (PresetsFile::at(dir.path()), PresetsFile::at(dir.path()));
        one.load().unwrap();
        other.save(&Change::Add(mine("y", "Theirs"))).unwrap();
        let saved = one.save(&Change::Add(mine("x", "Mine"))).unwrap();
        assert_eq!(saved.all().count(), 4);
    }

    #[test]
    fn two_writers_keep_each_others_changes_to_a_preset() {
        let dir = dir();
        let (one, other) = (PresetsFile::at(dir.path()), PresetsFile::at(dir.path()));
        let x = mine("x", "Mine");
        one.save(&Change::Add(x.clone())).unwrap();
        let mut larger = x.clone();
        larger.typography.size = 14.0;
        larger.typography.leading = 18.0;
        one.save(&edit(x.clone(), larger.clone())).unwrap();
        let renamed = mine("x", "Ours");
        let saved = other.save(&edit(x.clone(), renamed.clone())).unwrap();
        let both = Preset {
            name: "Ours".to_owned(),
            ..larger
        };
        assert_eq!(saved.get(&x.id), Some(&both));
        // Deleted by one, a change by the other doesn't bring it back.
        one.save(&Change::Delete(x.id.clone())).unwrap();
        let saved = other.save(&edit(x, renamed)).unwrap();
        assert_eq!(saved, Presets::default());
        assert!(!text(&dir).contains("Ours"));
    }

    #[test]
    fn a_built_in_preset_gets_no_row() {
        let dir = dir();
        let file = PresetsFile::at(dir.path());
        file.save(&Change::Add(mine("a4", "Mine"))).unwrap();
        assert!(!text(&dir).contains("Mine"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_the_file_stays_one() {
        let dir = dir();
        let real = dir.path().join("dotfiles.toml");
        fs::write(&real, "version = 1\n").unwrap();
        let file = PresetsFile::at(dir.path());
        std::os::unix::fs::symlink(&real, file.path()).unwrap();
        file.save(&Change::Add(mine("x", "Mine"))).unwrap();
        assert!(fs::symlink_metadata(file.path()).unwrap().is_symlink());
        assert!(fs::read_to_string(&real).unwrap().contains("Mine"));
        // One whose file is yet to be made.
        fs::remove_file(&real).unwrap();
        file.save(&Change::Add(mine("x", "Mine"))).unwrap();
        assert!(fs::read_to_string(&real).unwrap().contains("Mine"));
    }

    #[test]
    fn writers_at_the_same_time_all_write() {
        let dir = dir();
        std::thread::scope(|s| {
            for writer in 0..4 {
                let file = PresetsFile::at(dir.path());
                s.spawn(move || {
                    for n in 0..25 {
                        let preset = mine(&format!("{writer}-{n}"), "Mine");
                        file.save(&Change::Add(preset)).unwrap();
                    }
                });
            }
        });
        let left = fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(left, 1, "only the file itself");
    }

    #[test]
    fn keys_and_rows_from_a_newer_noido_survive() {
        let dir = dir();
        write(
            &dir,
            "version = 1\nshade = \"dark\"\n[defaults]\ncomic = \"c\"\n\
             [[presets]]\nid = \"x\"\nname = \"X\"\ncolumns = 2\n\
             [[presets]]\nkind = \"other\"\n",
        );
        let file = PresetsFile::at(dir.path());
        let mut presets = file.load().unwrap();
        assert_eq!(presets.all().count(), 3);
        file.save(&Change::Add(mine("y", "Y"))).unwrap();
        let x = presets.get(&id("x")).unwrap().clone();
        file.save(&edit(x, mine("x", "X"))).unwrap();
        presets = file
            .save(&Change::Default(TextKind::Epub, id("y")))
            .unwrap();
        assert_eq!(presets.all().count(), 4);
        let text = text(&dir);
        for kept in [
            "shade = \"dark\"",
            "comic = \"c\"",
            "columns = 2",
            "kind = \"other\"",
        ] {
            assert!(text.contains(kept), "{kept} is gone: {text}");
        }
    }

    #[test]
    fn a_change_leaves_the_rest_of_the_file_as_it_was() {
        let dir = dir();
        let file = PresetsFile::at(dir.path());
        for of in ["x", "y", "z"] {
            file.save(&Change::Add(mine(of, of))).unwrap();
        }
        let epub = |of: &str| Change::Default(TextKind::Epub, id(of));
        file.save(&epub("y")).unwrap();
        // The reader's comments, and an order of their own.
        let own = text(&dir)
            .replace("version = 1\n", "# Mine.\nversion = 1 # one\n")
            .replace("epub = \"y\"", "later = 1\nepub = \"y\" # books")
            .replace("id = \"x\"", "# For novels.\nnew = [1, 2]\nid = \"x\"")
            .replace("size = 13.0", "size = 13.00 # points")
            .replace("id = \"z\"", "id = \"z\" # last");
        write(&dir, &own);
        file.save(&epub("x")).unwrap();
        let own = own.replace("epub = \"y\"", "epub = \"x\"");
        assert_eq!(text(&dir), own);
        file.save(&Change::Default(TextKind::Epub, id("y")))
            .unwrap();
        file.save(&Change::Delete(id("y"))).unwrap();
        let after = text(&dir);
        assert!(!after.contains("\"y\""), "{after}");
        for kept in [
            "# Mine.\nversion = 1 # one\n",
            "# For novels.\nnew = [1, 2]\nid = \"x\"\n",
            "id = \"z\" # last\n",
            "later = 1\n",
        ] {
            assert!(after.contains(kept), "{kept}: {after}");
        }
        let mut larger = mine("z", "z");
        larger.typography.size = 14.0;
        file.save(&edit(mine("z", "z"), larger)).unwrap();
        let (x, z) = after.split_once("id = \"z\"").unwrap();
        let z = z.replace("size = 13.00 # points", "size = 14.0 # points");
        assert_eq!(text(&dir), format!("{x}id = \"z\"{z}"));
    }

    #[test]
    fn presets_written_in_one_line_are_saved() {
        let dir = dir();
        let file = PresetsFile::at(dir.path());
        write(
            &dir,
            "# Mine.\npresets = [{ id = \"x\", name = \"X\", later = 1 }]\n\
             defaults = { epub = \"x\", later = 2 }\n",
        );
        file.save(&Change::Add(mine("y", "Y"))).unwrap();
        let saved = file
            .save(&Change::Default(TextKind::Epub, id("y")))
            .unwrap();
        assert_eq!(file.load().unwrap(), saved);
        assert_eq!(saved.default_for(TextKind::Epub), &id("y"));
        assert_eq!(saved.all().count(), 4);
        let (_, table) = file.read().unwrap();
        assert_eq!(table["presets"][0]["later"].as_integer(), Some(1));
        assert_eq!(table["defaults"]["later"].as_integer(), Some(2));
        assert!(text(&dir).starts_with("# Mine.\n"), "{}", text(&dir));
    }

    #[test]
    fn values_out_of_range_are_mended_when_read() {
        let dir = dir();
        write(
            &dir,
            "[[presets]]\nid = \"x\"\nname = \"X\"\nwidth = 9000\nsize = nan\n",
        );
        let presets = PresetsFile::at(dir.path()).load().unwrap();
        let typography = &presets.get(&id("x")).unwrap().typography;
        assert_eq!((typography.width, typography.size), (500.0, 12.0));
    }

    #[test]
    fn a_wrong_typed_or_missing_value_costs_only_itself() {
        let dir = dir();
        write(
            &dir,
            "[[presets]]\nid = \"x\"\nname = \"X\"\nleft = \"wide\"\nright = 20\ntext = 3\n",
        );
        let presets = PresetsFile::at(dir.path()).load().unwrap();
        let expected = Typography {
            right: 20.0,
            ..Typography::a4()
        };
        assert_eq!(presets.get(&id("x")).unwrap().typography, expected);
    }

    #[test]
    fn a_built_in_id_in_the_file_is_ignored_and_the_first_of_two_alike_counts() {
        let dir = dir();
        write(
            &dir,
            "[[presets]]\nid = \"a4\"\nname = \"Not this\"\n\
             [[presets]]\nid = \"x\"\nname = \"First\"\n\
             [[presets]]\nid = \"x\"\nname = \"Second\"\n",
        );
        let presets = PresetsFile::at(dir.path()).load().unwrap();
        let names: Vec<&str> = presets.all().map(|p| &*p.name).collect();
        assert_eq!(names, ["Pocketbook", "A4", "First"]);
    }

    #[test]
    fn a_damaged_or_newer_file_is_not_saved_over() {
        for contents in [
            "not toml [",
            "version = 2\n",
            "version = \"1\"\n",
            "presets = 3\n",
        ] {
            let dir = dir();
            write(&dir, contents);
            let file = PresetsFile::at(dir.path());
            assert!(file.load().is_err(), "{contents}");
            for change in [
                Change::Add(mine("x", "Mine")),
                Change::Default(TextKind::Epub, id("a4")),
                Change::Delete(id("x")),
            ] {
                let error = file.save(&change).unwrap_err();
                assert!(matches!(error, SaveError::Load(_)), "{contents}: {error:?}");
            }
            assert_eq!(text(&dir), contents);
            let mut presets = Presets::default();
            presets.add(id("x"), "Mine", Typography::a4());
            file.replace(&presets).unwrap();
            assert_eq!(file.load().unwrap(), presets, "{contents}");
        }
    }

    #[test]
    fn a_newer_file_says_which_file_it_is() {
        let dir = dir();
        write(&dir, "version = 2\n");
        let error = PresetsFile::at(dir.path()).load().unwrap_err().to_string();
        assert!(error.contains("presets file is version 2"), "{error}");
    }

    #[test]
    fn ids_are_not_alike() {
        let (one, other) = (fresh_id(), fresh_id());
        assert_ne!(one, other);
        assert_eq!(one.0.len(), 16);
    }

    fn add_named(file: &PresetsFile, id: &str, name: &str) -> Presets {
        let preset = Preset {
            id: PresetId(id.into()),
            name: name.into(),
            typography: Typography::a4(),
        };
        file.save(&Change::Add(preset)).unwrap()
    }

    /// The names of the reader's presets.
    fn own_names(presets: &Presets) -> Vec<&str> {
        presets.all().skip(2).map(|p| &*p.name).collect()
    }

    fn renamed(file: &PresetsFile, id: &str, name: &str) -> Presets {
        let old = file
            .load()
            .unwrap()
            .get(&PresetId(id.into()))
            .unwrap()
            .clone();
        let new = Preset {
            name: name.into(),
            ..old.clone()
        };
        file.save(&Change::Edit { old, new }).unwrap()
    }

    #[test]
    fn a_change_to_one_preset_leaves_the_names_of_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let file = PresetsFile::at(dir.path());
        add_named(&file, "1", "New preset");
        let two = add_named(&file, "2", "New preset");
        assert_eq!(own_names(&two), ["New preset", "New preset 2"]);
        let novel = renamed(&file, "1", "Novel");
        assert_eq!(own_names(&novel), ["Novel", "New preset 2"]);
        // The one renamed gives way, though it is first.
        let taken = renamed(&file, "1", "New preset 2");
        assert_eq!(own_names(&taken), ["New preset 2 2", "New preset 2"]);
        let left = file.save(&Change::Delete(PresetId("1".into()))).unwrap();
        assert_eq!(own_names(&left), ["New preset 2"]);
        assert_eq!(file.load().unwrap(), left);
    }

    #[test]
    fn names_alike_in_a_file_keep_their_numbers_once_it_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let file = PresetsFile::at(dir.path());
        let rows = "[[presets]]\nid = '1'\nname = 'X'\n[[presets]]\nid = '2'\nname = 'X'\n";
        fs::write(file.path(), rows).unwrap();
        let left = file.save(&Change::Delete(PresetId("1".into()))).unwrap();
        assert_eq!(own_names(&left), ["X 2"]);
    }

    #[test]
    fn a_margin_set_beside_values_out_of_range_holds() {
        let dir = tempfile::tempdir().unwrap();
        let file = PresetsFile::at(dir.path());
        let row = "[[presets]]\nid = 'x'\nname = 'X'\nleft = 300.0\nright = 100.0\nnew = 1\n";
        fs::write(file.path(), row).unwrap();
        let id = PresetId("x".into());
        let old = file.load().unwrap().get(&id).unwrap().clone();
        let mut new = old.clone();
        new.typography.set(noido_core::Field::Left, 100.0);
        let saved = file
            .save(&Change::Edit {
                old,
                new: new.clone(),
            })
            .unwrap();
        assert_eq!(saved.get(&id), Some(&new));
        // What this noido doesn't know stays.
        assert!(fs::read_to_string(file.path()).unwrap().contains("new = 1"));
    }
}
