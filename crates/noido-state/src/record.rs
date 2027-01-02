//! The id and the dates of a highlight or note, as its row in the file has
//! them.

use noido_core::{Record, Seconds};
use serde::{Deserialize, Serialize};
use toml::value::{Date, Datetime, Offset, Time};

/// The names of the fields: what a row is compared without.
pub(crate) const FIELDS: [&str; 3] = ["id", "created", "changed"];

/// A [`Record`] as the fields of the row it is on. One that can't be read is
/// as good as none, and costs the row nothing.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct StoredRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<toml::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    created: Option<toml::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    changed: Option<toml::Value>,
}

impl StoredRecord {
    pub(crate) fn new(record: &Record) -> Self {
        let date = |seconds: Option<Seconds>| Some(toml::Value::Datetime(to_date(seconds?)?));
        Self {
            id: record.id.clone().map(toml::Value::String),
            created: date(record.created),
            changed: date(record.changed),
        }
    }

    pub(crate) fn record(&self) -> Record {
        let seconds = |date: &Option<toml::Value>| from_date(date.as_ref()?.as_datetime()?);
        Record {
            id: (self.id.as_ref().and_then(toml::Value::as_str)).map(str::to_owned),
            created: seconds(&self.created),
            changed: seconds(&self.changed),
        }
    }
}

const DAY: u64 = 86_400;

/// The days from 1 March of the year 0 to 1970-01-01. With the year starting
/// in March, a leap day is its last.
const DAYS_TO_1970: u64 = 719_468;

/// `seconds` in UTC; `None` past the year 9999, which TOML can't write.
fn to_date(seconds: Seconds) -> Option<Datetime> {
    let days = seconds / DAY + DAYS_TO_1970;
    // Every 400 years have the same days.
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    // From March on, each five months have 153 days.
    let month = (5 * day + 2) / 153;
    let date = Date {
        day: (day - (153 * month + 2) / 5 + 1) as u8,
        month: (if month < 10 { month + 3 } else { month - 9 }) as u8,
        year: u16::try_from(era * 400 + year + u64::from(month >= 10))
            .ok()
            .filter(|year| *year <= 9999)?,
    };
    let rest = seconds % DAY;
    Some(Datetime {
        date: Some(date),
        time: Some(Time {
            hour: (rest / 3600) as u8,
            minute: (rest / 60 % 60) as u8,
            second: Some((rest % 60) as u8),
            nanosecond: None,
        }),
        offset: Some(Offset::Z),
    })
}

/// The time that `date` says; `None` if it doesn't say which time zone it is
/// in, or for one before 1970.
fn from_date(date: &Datetime) -> Option<Seconds> {
    let Datetime {
        date: Some(date),
        time: Some(time),
        offset: Some(offset),
    } = date
    else {
        return None;
    };
    let (year, month) = (i64::from(date.year), i64::from(date.month));
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let days = 365 * year + year.div_euclid(4) - year.div_euclid(100)
        + year.div_euclid(400)
        + (153 * month + 2) / 5
        + i64::from(date.day)
        - 1
        - DAYS_TO_1970 as i64;
    let minutes = match offset {
        Offset::Z => 0,
        Offset::Custom { minutes } => i64::from(*minutes),
    };
    let seconds = days * DAY as i64
        + i64::from(time.hour) * 3600
        + (i64::from(time.minute) - minutes) * 60
        + i64::from(time.second.unwrap_or(0));
    u64::try_from(seconds).ok()
}

#[cfg(test)]
mod tests {
    use noido_core::{Annotation, HighlightColour, Location, Note, Record};
    use tempfile::TempDir;

    use super::{from_date, to_date};
    use crate::{DocKey, DocState, Store, read_text};

    const ID: &str = "3b241101-e2bb-4255-8caf-4136c566a962";

    fn at(char: usize) -> Location {
        Location { part: 0, char }
    }

    fn highlight() -> Annotation {
        Annotation::range(at(3), at(9), HighlightColour::Green)
    }

    fn with_record(annotation: Annotation) -> Annotation {
        Annotation {
            record: Record {
                id: Some(ID.into()),
                created: Some(1_798_898_709),
                changed: Some(1_798_965_000),
            },
            ..annotation
        }
    }

    /// What is in the file after a save of `annotations`, and what is read
    /// back once `edit` is made to it.
    fn saved(
        annotations: Vec<Annotation>,
        edit: impl FnOnce(&str) -> String,
    ) -> (String, Vec<Annotation>) {
        saved_in(&TempDir::new().unwrap(), annotations, edit)
    }

    /// The same for what is kept in `dir`, after it is loaded.
    fn saved_in(
        dir: &TempDir,
        annotations: Vec<Annotation>,
        edit: impl FnOnce(&str) -> String,
    ) -> (String, Vec<Annotation>) {
        let store = Store::at(dir.path());
        let key = DocKey::new(b"a", std::path::Path::new("/books/a.pdf"));
        let (slot, _) = store.load(key.clone());
        let state = DocState {
            annotations,
            ..DocState::default()
        };
        store.save(&slot, &state).unwrap();
        store.flush();
        let file = store.state_path(&slot);
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, edit(&text)).unwrap();
        let read = Store::at(dir.path()).load(key).1.unwrap();
        (text, read.annotations)
    }

    #[test]
    fn a_record_is_written_and_read_back() {
        let both = vec![
            with_record(highlight()),
            with_record(Annotation::spot(at(5), Note::new("n"))),
        ];
        let (text, read) = saved(both.clone(), str::to_owned);
        let lines = format!(
            "id = \"{ID}\"\ncreated = 2027-01-02T14:05:09Z\nchanged = 2027-01-03T08:30:00Z\n"
        );
        assert_eq!(text.matches(&lines).count(), 2, "{text}");
        assert_eq!(read, both);
    }

    #[test]
    fn a_row_without_a_record_has_none() {
        let (text, read) = saved(vec![highlight()], str::to_owned);
        assert!(!text.contains("created"), "{text}");
        assert_eq!(read, [highlight()]);
    }

    #[test]
    fn what_cannot_be_read_costs_neither_the_row_nor_the_rest() {
        let whole = with_record(highlight());
        let read = |from: &str, to: &str| {
            let edit = |text: &str| {
                assert!(text.contains(from), "{text}");
                text.replace(from, to)
            };
            let mut read = saved(vec![whole.clone()], edit).1;
            assert_eq!(read.len(), 1, "{to}");
            read.remove(0).record
        };
        let created = "2027-01-02T14:05:09Z";
        for bad in [
            "\"soon\"",
            "7",
            "2027-01-02T14:05:09",
            "2027-01-02",
            "1969-12-31T23:59:59Z",
        ] {
            let expected = Record {
                created: None,
                ..whole.record.clone()
            };
            assert_eq!(read(created, bad), expected, "{bad}");
        }
        let expected = Record {
            id: None,
            ..whole.record.clone()
        };
        assert_eq!(read(&format!("\"{ID}\""), "7"), expected);
        assert_eq!(read(ID, "any text").id.as_deref(), Some("any text"));
    }

    /// What is damaged, or from a newer noido, and what is not its own.
    #[test]
    fn a_record_survives_what_else_is_in_the_file() {
        let note = with_record(Annotation::spot(at(5), Note::new("n")));
        let both = vec![with_record(highlight()), note.clone()];
        let line = |text: &str, key: &str| {
            let found = text.lines().find(|line| line.starts_with(key));
            found
                .unwrap_or_else(|| panic!("no {key} in {text}"))
                .to_owned()
        };
        for (key, other, costs) in [
            ("zoom = ", "zoom = 7", 0),
            ("page = ", "page = \"x\"", 0),
            ("sidebar_tab = ", "sidebar_tab = \"new\"", 0),
            ("version = ", "version = 1\nnewer = 5", 0),
            ("start_char = ", "start_char = \"x\"", 1),
        ] {
            let dir = TempDir::new().unwrap();
            let edit = |text: &str| text.replacen(&line(text, key), other, 1);
            let (_, read) = saved_in(&dir, both.clone(), edit);
            assert_eq!(read, both[costs..], "{other}");
            // Saved again by this noido, from what it has read.
            let (text, read) = saved_in(&dir, read, str::to_owned);
            assert_eq!(read, both[costs..], "{other}, saved again");
            let date = "\ncreated = 2027-01-02T14:05:09Z\n";
            assert_eq!(text.matches(date).count(), 2 - costs, "{other}: {text}");
        }
    }

    #[test]
    fn dates_convert_both_ways() {
        for (seconds, date) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_827_696, "2000-02-29T12:34:56Z"),
            (4_107_542_399, "2100-02-28T23:59:59Z"),
            (4_107_542_400, "2100-03-01T00:00:00Z"),
            (253_402_300_799, "9999-12-31T23:59:59Z"),
        ] {
            assert_eq!(to_date(seconds).unwrap().to_string(), date);
            assert_eq!(from_date(&date.parse().unwrap()), Some(seconds));
        }
        assert_eq!(to_date(253_402_300_800), None);
        assert_eq!(to_date(u64::MAX), None);
        let elsewhere = |date: &str| from_date(&date.parse().unwrap());
        assert_eq!(elsewhere("1970-01-01T02:00:07+02:00"), Some(7));
        assert_eq!(elsewhere("1969-12-31T19:00:07.9-05:00"), Some(7));
    }

    #[test]
    fn every_day_has_a_date_of_its_own() {
        // Over 400 years all leap years come around.
        let mut before = String::new();
        for day in 0..146_097 {
            let date = to_date(day * 86_400).unwrap();
            assert_eq!(from_date(&date), Some(day * 86_400));
            let date = date.to_string();
            assert!(before < date, "{before} {date}");
            before = date;
        }
    }

    #[test]
    fn an_entry_has_a_note_with_or_without_its_record() {
        let quoted = |char| Annotation {
            quote: Some(noido_core::Quote {
                exact: "cat".into(),
                ..Default::default()
            }),
            ..Annotation::range(at(char), at(char + 3), HighlightColour::Green)
        };
        let note = |char| Annotation::spot(at(char), Note::new("n"));
        let entry = |annotations| read_text(&saved(annotations, str::to_owned).0).unwrap();
        let without = entry(vec![quoted(3), note(5)]);
        let with = entry(vec![with_record(quoted(3)), with_record(note(5))]);
        for (one, other) in [(&without, &with), (&with, &without)] {
            assert!(one.has_all_of(other));
            assert!(one.has_notes_of(other));
        }
        let moved = entry(vec![with_record(quoted(4)), with_record(note(5))]);
        assert!(moved.has_notes_of(&without));
        assert!(!moved.has_all_of(&without));
    }
}
