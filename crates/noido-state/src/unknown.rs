//! What a newer noido wrote into a state entry that this one doesn't
//! know: kept from the load and written back with the next save, so an
//! older build that opens and saves a document loses none of it.
//!
//! Three kinds are kept: keys at the top of the entry, fields on a
//! highlight or note row (matched again to the row by its place, and
//! among rows at one place by their order), and
//! whole note rows of a kind this build doesn't know.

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
const LEFT_OUT: &[&str] = &["scale_to_fit", "highlights", "notes", "pins", "pages"];

/// A row's place, by the values of its naming fields, then how many rows
/// before it had the same place.
type RowId = (Vec<Option<toml::Value>>, usize);

/// The unknown parts of one entry.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Unknown {
    top: toml::Table,
    highlights: Vec<(RowId, toml::Table)>,
    notes: Vec<(RowId, toml::Table)>,
    foreign_notes: Vec<toml::Value>,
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
        let known_highlights = rows(known, "highlights");
        let raw_highlights: Vec<_> = rows(raw, "highlights").into_iter().map(unalias).collect();
        let highlights = raw_highlights
            .iter()
            .zip(ids(&raw_highlights, HIGHLIGHT_ID))
            .zip(&known_highlights)
            .filter_map(|((row, id), known)| extra(row, known, id))
            .collect();
        let known_notes = rows(known, "notes");
        let mut notes = Vec::new();
        let mut foreign_notes = Vec::new();
        let raw_notes = rows(raw, "notes");
        let note_ids = ids(&raw_notes, NOTE_ID);
        for ((row, id), known) in raw_notes.into_iter().zip(note_ids).zip(&known_notes) {
            let kind = row.get("kind").and_then(toml::Value::as_str);
            if kind.is_some_and(|kind| KNOWN_KINDS.contains(&kind)) {
                notes.extend(extra(&row, known, id));
            } else {
                foreign_notes.push(toml::Value::Table(row));
            }
        }
        Self {
            top,
            highlights,
            notes,
            foreign_notes,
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
        if !self.foreign_notes.is_empty() {
            let notes = table
                .entry("notes")
                .or_insert_with(|| toml::Value::Array(Vec::new()));
            if let Some(notes) = notes.as_array_mut() {
                notes.extend(self.foreign_notes.iter().cloned());
            }
        }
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
    let mut ids: Vec<RowId> = Vec::new();
    for row in rows {
        let place: Vec<_> = fields
            .iter()
            .map(|field| row.get(*field).cloned())
            .collect();
        let before = ids.iter().filter(|(p, _)| *p == place).count();
        ids.push((place, before));
    }
    ids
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
    let Some(rows) = table.get_mut(name).and_then(toml::Value::as_array_mut) else {
        return;
    };
    let row_ids = ids(rows.iter().filter_map(toml::Value::as_table), fields);
    for (row, row_id) in rows
        .iter_mut()
        .filter_map(toml::Value::as_table_mut)
        .zip(row_ids)
    {
        if let Some((_, extra)) = kept.iter().find(|(id, _)| *id == row_id) {
            for (key, value) in extra {
                row.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
    }
}
