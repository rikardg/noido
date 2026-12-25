//! Changing a TOML file without losing what else the reader has in it: the
//! comments, the order, and how a value is written.

use toml::{Table, Value};
use toml_edit::{ArrayOfTables, DocumentMut, InlineTable, Item, TableLike, TomlError};

/// `text`, which holds `old`, changed to hold `new`. What is alike in the
/// two is left as it is written; a changed value keeps the comment on its
/// line.
pub(crate) fn carry(text: &str, old: &Table, new: &Table) -> Result<String, TomlError> {
    let mut document: DocumentMut = text.parse()?;
    carry_table(document.as_table_mut(), old, new);
    Ok(document.to_string())
}

fn carry_table(table: &mut dyn TableLike, old: &Table, new: &Table) {
    for key in old.keys().filter(|key| !new.contains_key(*key)) {
        table.remove(key);
    }
    for (key, value) in new {
        let was = old.get(key);
        if was == Some(value) {
            continue;
        }
        let Some(item) = table.get_mut(key) else {
            table.insert(key, item_of(value));
            continue;
        };
        match (was, value) {
            (Some(Value::Table(was)), Value::Table(value)) if item.is_table_like() => {
                if let Some(table) = item.as_table_like_mut() {
                    carry_table(table, was, value);
                }
            }
            (Some(Value::Array(was)), Value::Array(value)) if item.is_array_of_tables() => {
                if let Some(rows) = item.as_array_of_tables_mut() {
                    carry_rows(rows, was, value);
                }
            }
            _ => match item.as_value_mut() {
                Some(written) => {
                    let decor = written.decor().clone();
                    *written = value_of(value);
                    *written.decor_mut() = decor;
                }
                None => *item = item_of(value),
            },
        }
    }
}

/// [`carry`] for a list of tables that each have an `id`: `new` is `old`
/// without some of them, and with others after them.
fn carry_rows(rows: &mut ArrayOfTables, old: &[Value], new: &[Value]) {
    let mut left = new.iter().filter_map(Value::as_table).peekable();
    let mut at = 0;
    for was in old.iter().filter_map(Value::as_table) {
        match left.next_if(|row| row.get("id") == was.get("id")) {
            Some(row) => {
                if let Some(table) = rows.get_mut(at) {
                    carry_table(table, was, row);
                }
                at += 1;
            }
            None => {
                rows.remove(at);
            }
        }
    }
    rows.extend(left.map(table_of));
}

/// `value` as it is written where there was nothing.
fn item_of(value: &Value) -> Item {
    match value {
        Value::Table(table) => Item::Table(table_of(table)),
        Value::Array(rows) if !rows.is_empty() && rows.iter().all(Value::is_table) => {
            let rows = rows.iter().filter_map(Value::as_table).map(table_of);
            Item::ArrayOfTables(rows.collect())
        }
        value => Item::Value(value_of(value)),
    }
}

fn table_of(table: &Table) -> toml_edit::Table {
    let items = table.iter().map(|(key, value)| (key, item_of(value)));
    items.collect()
}

/// `value` in one line.
fn value_of(value: &Value) -> toml_edit::Value {
    match value {
        Value::String(text) => text.into(),
        Value::Integer(number) => (*number).into(),
        Value::Float(number) => (*number).into(),
        Value::Boolean(on) => (*on).into(),
        Value::Datetime(when) => (*when).into(),
        Value::Array(values) => values.iter().map(value_of).collect(),
        Value::Table(table) => {
            let values = table.iter().map(|(key, value)| (key, value_of(value)));
            values.collect::<InlineTable>().into()
        }
    }
}
