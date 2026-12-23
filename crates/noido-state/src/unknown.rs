//! What a newer noido wrote into a state entry that this one doesn't
//! know: kept from the load and written back with the next save, so an
//! older build that opens and saves a document loses none of it.
//!
//! Three kinds are kept: keys at the top of the entry, fields on a
//! highlight or note row (matched again to the row by its place, and
//! among rows at one place by their order), and whole rows that this build
//! doesn't read: notes of a kind, and notes and highlights in a colour,
//! that it doesn't know. Those rows say which contents their places are for
//! once that is no longer what the entry says of the others.

use std::collections::HashMap;

use crate::{MARK, StoredColour};

/// The fields that name a highlight row: its ends.
const HIGHLIGHT_ID: &[&str] = &["start_part", "start_char", "end_part", "end_char"];
/// The fields that name a note row: its kind and place.
const NOTE_ID: &[&str] = &["kind", "part", "char"];
/// Old names for highlight fields, read as the new ones: not unknown.
const ALIASES: &[(&str, &str)] = &[("start_page", "start_part"), ("end_page", "end_part")];
/// The note kinds this build reads.
const KNOWN_KINDS: &[&str] = &["spot"];

/// This build's own keys at the top of an entry that it leaves out when
/// they are empty or off: there all the same, they are not unknown.
/// `window` is one that older builds wrote, the name of a file that is gone.
const LEFT_OUT: &[&str] = &[
    "scale_to_fit",
    "highlights",
    "notes",
    "pins",
    "pages",
    "window",
];

/// A row's place, by the values of its naming fields written out, then how
/// many rows before it had the same place.
type RowId = (String, usize);

/// The unknown parts of one entry.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Unknown {
    top: toml::Table,
    highlights: Vec<(RowId, toml::Table)>,
    notes: Vec<(RowId, toml::Table)>,
    foreign_highlights: Vec<toml::Value>,
    foreign_notes: Vec<toml::Value>,
    /// The mark of the entry they were read from: which contents the places
    /// of the foreign rows are for. This build never looks for those rows.
    pub(crate) anchored_in: String,
}

impl Unknown {
    /// What `raw`, an entry as it was read, holds beyond `known`, the
    /// same entry written out again by this build.
    pub(crate) fn between(raw: &toml::Table, known: &toml::Table) -> Self {
        let top = raw
            .iter()
            .filter(|(key, _)| !known.contains_key(*key) && !LEFT_OUT.contains(&key.as_str()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let rows = |table: &toml::Table, name: &str| -> Vec<toml::Table> {
            table
                .get(name)
                .and_then(toml::Value::as_array)
                .map(|rows| {
                    rows.iter()
                        .filter_map(|row| row.as_table().cloned())
                        .collect()
                })
                .unwrap_or_default()
        };
        let raw_highlights = rows(raw, "highlights").into_iter().map(unalias).collect();
        let (highlights, foreign_highlights) = split(
            raw_highlights,
            &rows(known, "highlights"),
            HIGHLIGHT_ID,
            has_unknown_colour,
        );
        let (notes, foreign_notes) =
            split(rows(raw, "notes"), &rows(known, "notes"), NOTE_ID, |row| {
                let kind = row.get("kind").and_then(toml::Value::as_str);
                kind.is_none_or(|kind| !KNOWN_KINDS.contains(&kind)) || has_unknown_colour(row)
            });
        Self {
            top,
            highlights,
            notes,
            foreign_highlights,
            foreign_notes,
            anchored_in: String::new(),
        }
    }

    /// The keys at the top of the entry, with their values.
    pub(crate) fn top(&self) -> &toml::Table {
        &self.top
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.top.is_empty()
            && self.highlights.is_empty()
            && self.notes.is_empty()
            && self.foreign_highlights.is_empty()
            && self.foreign_notes.is_empty()
    }

    /// Puts what was kept back into `table`, an entry this build wrote:
    /// never over a key it wrote itself.
    pub(crate) fn merge_into(&self, table: &mut toml::Table) {
        for (key, value) in &self.top {
            table.entry(key.clone()).or_insert_with(|| value.clone());
        }
        merge_rows(table, "highlights", HIGHLIGHT_ID, &self.highlights);
        merge_rows(table, "notes", NOTE_ID, &self.notes);
        let moved_on =
            table.get(MARK).and_then(toml::Value::as_str) != Some(self.anchored_in.as_str());
        let mark = moved_on.then_some(self.anchored_in.as_str());
        add_rows(table, "highlights", &self.foreign_highlights, mark);
        add_rows(table, "notes", &self.foreign_notes, mark);
    }
}

/// Puts `foreign` after the rows of `table[name]`, those without a mark of
/// their own with `mark`.
fn add_rows(table: &mut toml::Table, name: &str, foreign: &[toml::Value], mark: Option<&str>) {
    if foreign.is_empty() {
        return;
    }
    let rows = table
        .entry(name)
        .or_insert_with(|| toml::Value::Array(Vec::new()));
    if let Some(rows) = rows.as_array_mut() {
        rows.extend(foreign.iter().cloned().map(|mut row| {
            if let (Some(mark), Some(row)) = (mark, row.as_table_mut()) {
                row.entry(MARK).or_insert_with(|| mark.into());
            }
            row
        }));
    }
}

/// Of the rows `raw`, which this build writes as `known`: the fields that
/// it doesn't know on those it reads, by their places, named by `fields`;
/// and the rows it doesn't read, which are `foreign`, whole.
fn split(
    raw: Vec<toml::Table>,
    known: &[toml::Table],
    fields: &[&str],
    foreign: impl Fn(&toml::Table) -> bool,
) -> (Vec<(RowId, toml::Table)>, Vec<toml::Value>) {
    let (whole, read): (Vec<_>, Vec<_>) = raw
        .into_iter()
        .zip(known)
        .partition(|(row, _)| foreign(row));
    // Numbered without the foreign rows, as the rows of a save are.
    let ids = ids(read.iter().map(|(row, _)| row), fields);
    let extras = read
        .iter()
        .zip(ids)
        .filter_map(|((row, known), id)| extra(row, known, id))
        .collect();
    let whole = whole.into_iter().map(|(row, _)| toml::Value::Table(row));
    (extras, whole.collect())
}

fn has_unknown_colour(row: &toml::Table) -> bool {
    row.get("colour").is_some_and(StoredColour::is_unknown)
}

/// Fields of the view that say one thing between them: with one given up,
/// the others mean another place.
const TOGETHER: &[&[&str]] = &[
    &["page", "x", "y"],
    &["anchor_part", "anchor_char", "layout"],
];

/// The view's values that this build couldn't read in an entry: kept while
/// the document still has what they were read as, so that a newer noido
/// finds them again. Once the reader has set another, that is what counts,
/// whatever comes after it.
#[derive(Debug, Default)]
pub(crate) struct Unread {
    values: toml::Table,
    /// The entry as it was read, in the form of a save.
    read_as: toml::Table,
}

impl Unread {
    pub(crate) fn new(values: toml::Table, read_as: toml::Table) -> Self {
        Self { values, read_as }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Puts the values into `table`, a save by this build, and forgets those
    /// whose field has another value there than it was given.
    pub(crate) fn merge_into(&mut self, table: &mut toml::Table) {
        let same = |field: &str| table.get(field) == self.read_as.get(field);
        self.values.retain(|field, _| {
            let field: &str = field;
            match TOGETHER.iter().find(|fields| fields.contains(&field)) {
                Some(fields) => fields.iter().all(|field| same(field)),
                None => same(field),
            }
        });
        table.extend(self.values.clone());
    }
}

/// `row` with its old field names given the new ones.
fn unalias(mut row: toml::Table) -> toml::Table {
    for (old, new) in ALIASES {
        if let Some(value) = row.remove(*old) {
            row.entry(*new).or_insert(value);
        }
    }
    row
}

/// Each of `rows`' places, numbered among the rows at the same place.
fn ids<'a>(rows: impl IntoIterator<Item = &'a toml::Table>, fields: &[&str]) -> Vec<RowId> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    rows.into_iter()
        .map(|row| {
            #[cfg(test)]
            tests::step();
            let place: Vec<_> = fields.iter().map(|field| row.get(*field)).collect();
            let place = format!("{place:?}");
            let count = seen.entry(place.clone()).or_default();
            *count += 1;
            (place, *count - 1)
        })
        .collect()
}

/// The fields of `row` that `known`, the same row written by this build,
/// doesn't have, with `id`, the row's place; `None` when there are none.
fn extra(row: &toml::Table, known: &toml::Table, id: RowId) -> Option<(RowId, toml::Table)> {
    let extra: toml::Table = row
        .iter()
        .filter(|(key, _)| !known.contains_key(*key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    (!extra.is_empty()).then_some((id, extra))
}

/// Gives each row of `table[name]` the kept fields of the row that was in
/// its place; a row that is gone takes its fields with it.
fn merge_rows(table: &mut toml::Table, name: &str, fields: &[&str], kept: &[(RowId, toml::Table)]) {
    if kept.is_empty() {
        return;
    }
    let Some(rows) = table.get_mut(name).and_then(toml::Value::as_array_mut) else {
        return;
    };
    let kept: HashMap<&RowId, &toml::Table> = kept.iter().map(|(id, extra)| (id, extra)).collect();
    let row_ids = ids(rows.iter().filter_map(toml::Value::as_table), fields);
    for (row, row_id) in rows
        .iter_mut()
        .filter_map(toml::Value::as_table_mut)
        .zip(row_ids)
    {
        if let Some(extra) = kept.get(&row_id) {
            for (key, value) in *extra {
                row.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::Unknown;

    thread_local! {
        /// How many rows were looked at to number them.
        static STEPS: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn step() {
        STEPS.set(STEPS.get() + 1);
    }

    /// An entry with `rows` highlights, two to a place.
    fn entry(rows: usize) -> toml::Table {
        let row = |i: usize| {
            format!(
                "[[highlights]]\nstart_part = {0}\nstart_char = 1\nend_part = {0}\nend_char = 2\n",
                i / 2
            )
        };
        toml::from_str(&(0..rows).map(row).collect::<String>()).unwrap()
    }

    #[test]
    fn numbering_the_rows_takes_a_step_for_each() {
        const ROWS: usize = 400;
        let known = entry(ROWS);
        let mut raw = known.clone();
        // Unknown fields on the second of two at one place.
        raw["highlights"][ROWS - 1]
            .as_table_mut()
            .unwrap()
            .insert("future".into(), 7.into());
        STEPS.set(0);
        let unknown = Unknown::between(&raw, &known);
        let mut saved = known.clone();
        unknown.merge_into(&mut saved);
        assert_eq!(saved, raw);
        assert!(STEPS.get() <= 2 * ROWS, "{} steps", STEPS.get());

        // With nothing kept, not even those.
        STEPS.set(0);
        Unknown::default().merge_into(&mut saved);
        assert_eq!(STEPS.get(), 0);
    }
}
