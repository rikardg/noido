//! Where the reader is in the document. The app says when they have moved, and
//! gets it back for the pages as they are.

use noido_core::{DocPoint, Location, Resume, ViewAnchor, clamp_to_page, resume};

use crate::Session;

/// The reading place.
impl Session {
    /// The reader has moved to `p`, a point that the app chooses. `first` is
    /// the first character in view in text that reflows. If there is no text
    /// from `p` on, give the next character in the document, or the last one
    /// before `p` if none follows. It is `None` only on fixed pages and in a
    /// document without text.
    ///
    /// Don't call it when the app itself has moved the pages, such as after a
    /// change of text size: the place would creep towards the start.
    ///
    /// It is saved like all else, so call
    /// [`save_settled`](Self::save_settled) or [`update`](Self::update) after
    /// it. Comes after [`replace`](Self::replace), and after
    /// [`keep_in`](Self::keep_in) if the document is saved. It does nothing
    /// before there is something to read, or in a document without pages.
    pub fn set_place(&mut self, p: DocPoint, first: Option<Location>) {
        // Without it the size of the page isn't known.
        if self.reader.is_none() {
            return;
        }
        let Some(p) = clamp_to_page(p, self.page_count(), |page| self.page_size(page)) else {
            return;
        };
        let layout = self.layout_key.clone();
        let state = self.state.get_or_insert_default();
        state.view.centre = p;
        state.anchor = first.map(|at| ViewAnchor { at, layout });
    }

    /// Where the reader was, on the pages as they are now. `None` if nothing is
    /// saved for the document, or if it has no pages. It is also `None` before
    /// [`replace`](Self::replace) and [`keep_in`](Self::keep_in); that doesn't
    /// mean that nothing is saved. A document that had only a highlight saved
    /// gives the top of page 1.
    pub fn place(&self) -> Option<Resume> {
        let state = self.state.as_ref()?;
        resume(
            state.view.centre,
            state.anchor.as_ref(),
            self.layout_key.as_deref(),
            &self.locations,
            self.page_count(),
            |page| self.page_size(page),
        )
    }

    fn page_count(&self) -> usize {
        self.texts.page_count()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use noido_core::{
        Caret, HighlightColour, History, PageTransform, PageTransforms, Pins, Place, Rotation,
        ZoomMode,
    };
    use noido_state::{DocKey, DocState, Frame};

    use super::*;
    use crate::Change;
    use crate::testing::{HANG, Kept, Lines, Open, PAGE, reading};

    /// Each is four characters, so line n starts at character 5n.
    const TEXT: [&str; 10] = [
        "aaaa", "bbbb", "cccc", "dddd", "eeee", "ffff", "gggg", "hhhh", "iiii", "jjjj",
    ];

    fn laid_out(on_page: usize) -> Lines {
        Lines::flowing(&TEXT, on_page)
    }

    fn point(page: usize, x: f32, y: f32) -> DocPoint {
        DocPoint { page, x, y }
    }

    /// The first character of a line of [`TEXT`].
    fn line(n: usize) -> Option<Location> {
        Some(Location {
            part: 0,
            char: 5 * n,
        })
    }

    /// The top of the line `n` with so many on a page.
    fn top(n: usize, on_page: usize) -> Option<Resume> {
        let y = 92.0 + 14.0 * (n % on_page) as f32;
        Some(Resume::Line(point(n / on_page, 0.0, y)))
    }

    fn save(s: &mut Open) {
        assert_eq!(s.save_and_wait(HANG), Ok(()));
    }

    #[test]
    fn a_place_comes_back_exactly_however_often() {
        let kept = Kept::new();
        let p = point(1, 3.1, 123.456_78);
        let mut s = kept.open(&laid_out(5));
        s.set_place(p, line(7));
        save(&mut s);
        for _ in 0..10 {
            let mut s = kept.next_start(&laid_out(5));
            let Some(Resume::Point(again)) = s.place() else {
                panic!("not the point: {:?}", s.place());
            };
            assert_eq!(again, p);
            s.set_place(again, line(7));
            save(&mut s);
        }
    }

    #[test]
    fn another_text_size_gives_the_top_of_the_line() {
        let kept = Kept::new();
        let mut s = kept.open(&laid_out(5));
        s.set_place(point(1, 3.0, 110.0), line(7));
        save(&mut s);
        assert_eq!(kept.next_start(&laid_out(3)).place(), top(7, 3));
    }

    #[test]
    fn text_sizes_in_a_row_keep_the_place() {
        let mut s = reading(&laid_out(5));
        let p = point(1, 3.0, 110.0);
        s.set_place(p, line(7));
        for on_page in [3, 1, 4, 2, 7] {
            s.change_to(&laid_out(on_page), Change::LaidOut);
            assert_eq!(s.place(), top(7, on_page), "{on_page} on a page");
        }
        s.change_to(&laid_out(5), Change::LaidOut);
        assert_eq!(s.place(), Some(Resume::Point(p)));
    }

    #[test]
    fn a_new_place_after_a_new_layout_is_in_that_layout() {
        let mut s = reading(&laid_out(5));
        s.set_place(point(1, 3.0, 110.0), line(7));
        s.change_to(&laid_out(3), Change::LaidOut);
        let p = point(0, 2.0, 95.0);
        s.set_place(p, line(0));
        assert_eq!(s.place(), Some(Resume::Point(p)));
        s.change_to(&laid_out(5), Change::LaidOut);
        assert_eq!(s.place(), top(0, 5));
    }

    /// What the desktop app may have saved.
    fn full_state() -> DocState {
        let turned = PageTransform {
            rotation: Rotation::R90,
            ..PageTransform::default()
        };
        let mut state = DocState {
            pins: Pins::from_sorted([1]),
            history: History::from_parts(vec![Place::Point(point(1, 2.0, 3.0))], Vec::new()),
            transforms: PageTransforms::from_records([(0, turned)]),
            frame: Some(Frame::sized(800.0, 600.0)),
            ..DocState::default()
        };
        state.view.zoom = ZoomMode::Custom;
        state.view.scale = 1.5;
        state.view.dual = true;
        state
    }

    #[test]
    fn a_place_leaves_the_rest_of_the_state_alone() {
        let kept = Kept::new();
        let mut s = kept.open(&laid_out(5));
        s.set_state(full_state());
        save(&mut s);
        let mut s = kept.next_start(&laid_out(5));
        let p = point(1, 3.0, 110.0);
        s.set_place(p, line(7));
        save(&mut s);

        let s = kept.next_start(&laid_out(5));
        let mut expected = full_state();
        expected.view.centre = p;
        let state = s.state().unwrap();
        assert_eq!(state.anchor.as_ref().map(|anchor| anchor.at), line(7));
        expected.anchor = state.anchor.clone();
        assert_eq!(*state, expected);
    }

    #[test]
    fn a_place_on_a_fixed_page_has_no_anchor() {
        let mut s = reading(&Lines::new(&["one", "two"]));
        let p = point(1, 3.0, 110.0);
        s.set_place(p, None);
        assert_eq!(s.place(), Some(Resume::Point(p)));
        assert_eq!(s.state().unwrap().anchor, None);
    }

    #[test]
    fn a_shorter_file_gives_a_page_that_exists() {
        let long = Lines::new(&["one", "two", "three"]);
        let short = Lines::new(&["one", "two"]);
        let kept = Kept::new();
        let mut s = kept.open(&long);
        s.set_place(point(2, 3.0, 110.0), None);
        save(&mut s);
        let on_last = Some(Resume::Point(point(1, 3.0, 110.0)));
        assert_eq!(kept.next_start(&short).place(), on_last);
    }

    #[test]
    fn a_file_that_became_shorter_while_open_gives_a_page_that_exists() {
        // Fixed pages, and then text whose words are gone too.
        let mut s = reading(&Lines::new(&["one", "two", "three"]));
        let p = point(2, 3.0, 110.0);
        s.set_place(p, None);
        s.edit_to(&Lines::new(&["one", "two"]));
        assert_eq!(s.place(), Some(Resume::Point(point(1, 3.0, 110.0))));
        s.edit_to(&Lines::new(&["one", "two", "three"]));
        assert_eq!(s.place(), Some(Resume::Point(p)), "it is long enough again");

        let mut s = reading(&laid_out(5));
        s.set_place(point(1, 3.0, 110.0), line(7));
        s.edit_to(&Lines::flowing(&TEXT[..3], 5));
        assert_eq!(s.place(), Some(Resume::Point(point(0, 3.0, 110.0))));
    }

    #[test]
    fn a_place_that_is_no_number_is_saved_once() {
        let kept = Kept::new();
        let mut s = kept.open(&laid_out(5));
        s.set_place(point(1, f32::NAN, f32::INFINITY), line(7));
        assert_eq!(s.place(), Some(Resume::Point(point(1, 0.0, 0.0))));
        save(&mut s);
        assert!(s.is_saved(), "it would be saved again and again");
        let s = kept.next_start(&laid_out(5));
        assert_eq!(s.place(), Some(Resume::Point(point(1, 0.0, 0.0))));
    }

    #[test]
    fn a_damaged_place_on_disk_does_not_keep_highlights_from_being_saved() {
        let kept = Kept::new();
        let engine = laid_out(5);
        let (slot, _) = kept.store.load(engine.key());
        let mut state = DocState::default();
        state.view.centre = point(1, f32::NAN, 110.0);
        state.view.scale = f32::NAN;
        kept.store.save(&slot, &state).unwrap();
        kept.store.flush();

        let mut s = kept.next_start(&engine);
        assert_eq!(s.place(), Some(Resume::Point(point(1, 0.0, 110.0))));
        let caret = |char| Caret { page: 0, char };
        s.add_highlight(caret(0), caret(4), HighlightColour::Yellow)
            .expect("it is on text");
        for now in 0..3 {
            s.save_settled(f64::from(now) * 2.0 * crate::SAVE_DELAY);
        }
        assert_eq!(s.wait_saved(HANG), Ok(()));
        assert_eq!(kept.next_start(&engine).list().len(), 1);
    }

    #[test]
    fn a_place_on_a_turned_page_goes_by_its_turned_size() {
        let mut s = reading(&Lines::new(&["one"]));
        let turned = PageTransform {
            rotation: Rotation::R90,
            ..PageTransform::default()
        };
        s.transforms
            .replace(PageTransforms::from_records([(0, turned)]));
        // Beyond the width of the page as it was.
        let p = point(0, PAGE.height - 12.0, 100.0);
        s.set_place(p, None);
        assert_eq!(s.place(), Some(Resume::Point(p)));
    }

    #[test]
    fn a_place_without_a_character_lets_go_of_the_one_before() {
        let mut s = reading(&laid_out(5));
        s.set_place(point(1, 3.0, 110.0), line(7));
        s.set_place(point(0, 3.0, 95.0), None);
        assert_eq!(s.state().unwrap().anchor, None);
    }

    #[test]
    fn a_place_set_before_there_is_something_to_read_is_ignored() {
        let map = laid_out(5).locations;
        let mut s = Session::new(2, map, std::sync::Arc::new(|| {}));
        s.set_place(point(1, 3.0, 110.0), line(7));
        assert_eq!(s.place(), None);
    }

    #[test]
    fn a_place_outside_the_page_is_brought_onto_it() {
        let mut s = reading(&laid_out(5));
        s.set_place(point(9, -4.0, 9000.0), line(7));
        let corner = point(1, 0.0, PAGE.height);
        assert_eq!(s.place(), Some(Resume::Point(corner)));
    }

    #[test]
    fn a_picture_page_keeps_its_point_and_goes_by_the_next_words() {
        let mut s = reading(&laid_out(5));
        // As if nothing but a picture were from there on the first page.
        let p = point(0, 0.0, 400.0);
        s.set_place(p, line(5));
        assert_eq!(s.place(), Some(Resume::Point(p)));
        s.change_to(&laid_out(3), Change::LaidOut);
        assert_eq!(s.place(), top(5, 3));
    }

    #[test]
    fn a_new_document_has_no_place_until_one_is_set() {
        let kept = Kept::new();
        let mut s = kept.open(&laid_out(5));
        assert_eq!(s.place(), None);
        s.set_place(point(0, 0.0, 0.0), line(0));
        assert_eq!(s.place(), Some(Resume::Point(point(0, 0.0, 0.0))));
    }

    #[test]
    fn a_document_without_pages_has_no_place() {
        let mut s = reading(&Lines::new(&[]));
        s.set_place(point(0, 1.0, 1.0), None);
        assert_eq!(s.place(), None);
    }

    #[test]
    fn a_place_set_after_a_saved_highlight_wins() {
        let kept = Kept::new();
        let mut s = kept.open(&laid_out(5));
        let caret = |char| Caret { page: 0, char };
        s.add_highlight(caret(0), caret(4), HighlightColour::Yellow)
            .expect("it is on text");
        save(&mut s);

        let mut s = kept.next_start(&laid_out(5));
        let first = Some(Resume::Point(point(0, 0.0, 0.0)));
        assert_eq!(s.place(), first, "what was saved with the highlight");
        let p = point(1, 3.0, 110.0);
        s.set_place(p, line(7));
        save(&mut s);

        let s = kept.next_start(&laid_out(5));
        assert_eq!(s.place(), Some(Resume::Point(p)));
        assert_eq!(s.list().len(), 1);
    }

    #[test]
    fn a_document_moved_to_the_path_brings_its_place() {
        let kept = Kept::new();
        let (old, new) = (Lines::new(&["a cat"]), Lines::new(&["a dog", "a cow"]));
        // The new one was read at a path that is gone.
        let contents = format!("{:?}", new.pages);
        let from = DocKey::of(contents.as_bytes(), Path::new("/papers/b.md"));
        let (slot, _) = kept.store.load(from);
        let p = point(1, 3.0, 110.0);
        // With a pin: one that has only a place isn't looked for.
        let mut state = DocState {
            pins: Pins::from_sorted([1]),
            ..DocState::default()
        };
        state.view.centre = p;
        kept.store.save(&slot, &state).unwrap();
        let mut s = kept.open(&old);
        s.set_place(point(0, 1.0, 50.0), None);
        save(&mut s);

        let moved = kept.store.finder().moved_here(&new.key());
        s.change_to(&new, Change::Other);
        assert_eq!(s.place(), None, "not that of the old one");
        s.restore_moved(moved.expect("not found"), new.key());
        assert_eq!(s.place(), Some(Resume::Point(p)));
    }
}
