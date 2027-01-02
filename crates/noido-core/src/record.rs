//! What is known of a highlight or note beside what the reader sees: which one
//! it is, and when it was made and changed.

/// A time: seconds since 1970, in UTC.
pub type Seconds = u64;

/// Which highlight or note one is, for good, and its dates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    /// Saved with it, and the same wherever it is saved. `None` for one that
    /// was saved without, until it is given one.
    pub id: Option<String>,
    /// When it was made, if that is known.
    pub created: Option<Seconds>,
    /// When the reader last changed it, if that is known. By the clock of the
    /// device, so it may be before [`created`](Self::created).
    pub changed: Option<Seconds>,
}

#[cfg(test)]
mod tests {
    use crate::{
        Annotation, AnnotationId, Annotations, Caret, HighlightColour, Location, LocationMap, Note,
        PageTextState, Quote, Record,
    };

    fn highlight(start: usize) -> Annotation {
        let at = |char| Location { part: 0, char };
        Annotation::range(at(start), at(start + 3), HighlightColour::Yellow)
    }

    fn spot(char: usize) -> Annotation {
        Annotation::spot(Location { part: 0, char }, Note::new("n"))
    }

    fn record(id: &str, created: u64, changed: u64) -> Record {
        Record {
            id: Some(id.into()),
            created: Some(created),
            changed: Some(changed),
        }
    }

    fn stamp(list: &mut Annotations, now: u64) {
        list.stamp(now, || "new".into());
    }

    /// One made at 10 by the id "a", and another that nothing is done to.
    fn two(one: Annotation) -> (Annotations, AnnotationId) {
        let mut list = Annotations::default();
        let id = list.add(one).unwrap();
        list.stamp(10, || "a".into());
        list.add(highlight(50)).unwrap();
        list.stamp(11, || "b".into());
        (list, id)
    }

    /// The record of `id` after `change` at 20; the other's stays.
    fn after(one: Annotation, change: impl FnOnce(&mut Annotations, AnnotationId)) -> Record {
        let (mut list, id) = two(one);
        change(&mut list, id);
        stamp(&mut list, 20);
        assert_eq!(list.items().last().unwrap().record, record("b", 11, 11));
        list.get(id).unwrap().record.clone()
    }

    #[test]
    fn a_new_one_gets_an_id_and_dates() {
        for one in [highlight(0), spot(0)] {
            assert_eq!(after(one, |_, _| ()), record("a", 10, 10));
        }
    }

    #[test]
    fn a_new_one_keeps_the_record_it_comes_with() {
        let mut list = Annotations::default();
        let known = Annotation {
            record: record("x", 3, 5),
            ..spot(0)
        };
        list.add(known).unwrap();
        stamp(&mut list, 20);
        assert_eq!(list.items()[0].record, record("x", 3, 5));
    }

    #[test]
    fn a_change_by_the_reader_sets_when_it_was_changed() {
        let caret = |char| Caret { page: 0, char };
        let now = record("a", 10, 20);
        let colour = |list: &mut Annotations, id| {
            assert!(list.set_colour(id, HighlightColour::Green));
        };
        assert_eq!(after(highlight(0), colour), now);
        let add_note = |list: &mut Annotations, id| assert!(list.set_note_text(id, "x"));
        assert_eq!(after(highlight(0), add_note), now);
        assert_eq!(after(spot(0), add_note), now, "another text");
        let remove_note = |list: &mut Annotations, id| assert!(list.set_note(id, None));
        let noted = Annotation {
            note: Some(Note::new("n")),
            ..highlight(0)
        };
        assert_eq!(after(noted, remove_note), now);
        let resize = |list: &mut Annotations, id| {
            let map = LocationMap::identity();
            let unknown = |_| PageTextState::Unknown;
            assert!(list.set_range(id, caret(0), caret(9), &map, unknown));
        };
        assert_eq!(after(highlight(0), resize), now);
    }

    #[test]
    fn what_the_reader_did_not_change_keeps_its_date() {
        let then = record("a", 10, 10);
        let card = |list: &mut Annotations, id| {
            assert!(list.set_card(id, Some([1.0, 2.0]), None));
        };
        assert_eq!(after(spot(0), card), then);
        let same = |list: &mut Annotations, id| {
            assert!(!list.set_colour(id, HighlightColour::Yellow));
        };
        assert_eq!(after(highlight(0), same), then);
        let found = |list: &mut Annotations, _| {
            list.contents_changed();
            list.fill_quotes(|_| Some(Quote::default()));
            let mut items = list.items().to_vec();
            items[0].set_span(Location { part: 0, char: 4 }, Location { part: 0, char: 7 });
            items[1].orphaned = true;
            list.anchored(items, &[]);
        };
        assert_eq!(after(highlight(0), found), then);
    }

    #[test]
    fn undo_and_redo_keep_the_id_and_count_as_changes() {
        let (mut list, id) = two(highlight(0));
        let now = |list: &Annotations| list.get(id).map(|a| a.record.clone());
        list.set_colour(id, HighlightColour::Green);
        stamp(&mut list, 20);
        list.remove(id).unwrap();
        stamp(&mut list, 21);
        assert!(list.undo(), "the removal");
        stamp(&mut list, 30);
        assert_eq!(now(&list), Some(record("a", 10, 30)));
        assert!(list.undo(), "the colour");
        stamp(&mut list, 31);
        assert_eq!(now(&list), Some(record("a", 10, 31)));
        assert!(list.redo());
        stamp(&mut list, 32);
        assert_eq!(now(&list), Some(record("a", 10, 32)));
        assert!(list.redo());
        stamp(&mut list, 33);
        assert_eq!(now(&list), None);
        assert_eq!(list.items()[0].record, record("b", 11, 11));
    }

    #[test]
    fn a_change_of_one_is_none_of_another_changed_before() {
        let (mut list, id) = two(highlight(0));
        list.set_colour(id, HighlightColour::Green);
        stamp(&mut list, 20);
        list.set_colour(list.ids()[1], HighlightColour::Green);
        stamp(&mut list, 30);
        let records: Vec<_> = list.items().iter().map(|a| a.record.clone()).collect();
        assert_eq!(records, [record("a", 10, 20), record("b", 11, 30)]);
    }

    #[test]
    fn a_making_that_is_undone_and_redone_keeps_its_id() {
        let mut list = Annotations::default();
        let id = list.add(spot(0)).unwrap();
        list.stamp(10, || "a".into());
        list.undo();
        stamp(&mut list, 20);
        list.redo();
        stamp(&mut list, 30);
        assert_eq!(list.get(id).unwrap().record, record("a", 10, 30));
    }

    #[test]
    fn one_from_before_gets_an_id_but_no_date_that_is_not_known() {
        let mut list = Annotations::from_items(vec![highlight(0), highlight(5)]);
        let mut next = ["a", "b"].into_iter();
        list.give_ids(|| next.next().unwrap().into());
        let only = |id: &str| Record {
            id: Some(id.into()),
            ..Record::default()
        };
        assert_eq!(list.items()[0].record, only("a"));
        assert_eq!(list.items()[1].record, only("b"));
        list.set_colour(list.ids()[0], HighlightColour::Pink);
        stamp(&mut list, 20);
        let changed = Record {
            changed: Some(20),
            ..only("a")
        };
        assert_eq!(list.items()[0].record, changed);
        assert!(!list.without_steps().has_steps());
        assert_eq!(list.without_steps().items(), list.items());
    }

    #[test]
    fn the_later_of_two_with_one_id_gets_another() {
        let with = |start, id: &str| Annotation {
            record: record(id, 1, 2),
            ..highlight(start)
        };
        let mut list = Annotations::from_items(vec![
            highlight(0),
            with(5, "a"),
            with(10, "a"),
            with(15, "b"),
        ]);
        // The first two that come up are there already.
        let mut next = ["a", "b", "c", "d"].into_iter();
        list.give_ids(|| next.next().unwrap().into());
        let ids: Vec<_> = (list.items().iter())
            .map(|a| a.record.id.as_deref().unwrap())
            .collect();
        assert_eq!(ids, ["c", "a", "d", "b"]);
        assert_eq!(list.items()[2].record.created, Some(1), "its dates stay");
    }
}
