//! Saving the state of the open document.

use std::time::Duration;

use noido_state::{DocKey, DocState, Moved, Slot, Store, Unwritten};

use crate::highlights::{Saved, Searched};
use crate::session::{Change, Session};

/// Seconds the document must stay unchanged before its state is saved.
pub const SAVE_DELAY: f64 = 2.0;

/// The state isn't on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotSaved {
    pub why: Unwritten,
    /// Whether highlights, notes, pins or turned pages would be lost by
    /// closing now, and not just the reading place.
    pub loses_work: bool,
}

/// Where the document is saved, and what was.
pub(crate) struct Saving {
    store: Store,
    slot: Slot,
    /// What was saved last, unless that has failed.
    saved: Option<DocState>,
    /// A state not saved yet, and the time it was first seen.
    changed: Option<(DocState, f64)>,
    /// Whether anything was ever saved for the document.
    was_saved: bool,
    /// Another document is read, whose state isn't here yet.
    on_hold: bool,
    /// A failed save is still to be told to the app.
    failed: bool,
    /// The app was told of a failure, and nothing has landed since.
    told: bool,
    /// Whether a state that couldn't be written out was already reported.
    warned: bool,
    /// Why the state couldn't even be written out for the store, until it
    /// can.
    unqueued: Option<Unwritten>,
}

impl Saving {
    /// Whether the last save has failed since this was last called: it isn't
    /// on disk after all.
    fn take_in_failure(&mut self) {
        if self.told && self.store.save_error(&self.slot).is_none() {
            // One has landed since.
            self.told = false;
        }
        if self.store.take_failure(&self.slot) {
            self.saved = None;
            self.failed |= !std::mem::replace(&mut self.told, true);
        }
    }

    /// Saves `state` once it has been unchanged for [`SAVE_DELAY`] at `now`;
    /// otherwise returns how long until then. The store writes on a thread
    /// of its own: while a write is under way the delay is reported too, so
    /// the app wakes to hear whether it failed. A failed one is saved again
    /// once the state has settled again: nothing else would wake the app.
    fn update(&mut self, state: DocState, now: f64) -> Option<f64> {
        if self.saved.as_ref() == Some(&state) {
            self.changed = None;
            return self.store.pending(&self.slot).then_some(SAVE_DELAY);
        }
        let since = match &self.changed {
            Some((changed, since)) if *changed == state => *since,
            _ => {
                self.changed = Some((state.clone(), now));
                now
            }
        };
        let left = SAVE_DELAY - (now - since);
        if left > 0.0 {
            return Some(left);
        }
        // Either way the app calls again: to hear how the write went, or
        // to try again.
        self.save(state);
        Some(SAVE_DELAY)
    }

    /// Queues `state` for writing.
    fn save(&mut self, state: DocState) {
        // Else with the clock started again, so that a state that can't be
        // written out isn't tried at each call.
        self.changed = None;
        match self.store.save(&self.slot, &state) {
            Ok(()) => {
                self.saved = Some(state);
                self.was_saved = true;
                self.unqueued = None;
            }
            Err(e) => {
                if !self.warned {
                    eprintln!("noido: cannot save the state of the document: {e}");
                    self.warned = true;
                }
                self.unqueued = Some(Unwritten::Failed {
                    why: e.to_string(),
                    kind: e.kind(),
                });
            }
        }
    }
}

/// Saving.
///
/// What is saved is found by comparing it with what was saved last, so it
/// makes no difference which call changed something, or whether that said so.
impl Session {
    /// Takes the highlights and notes in `saved`, and saves the document in
    /// `store` from now on. `slot` and `saved` are what [`Store::load`] gave.
    /// Comes after [`replace`](Self::replace) with [`Change::Other`]: only then
    /// is there text to look for the highlights in.
    ///
    /// Call [`Store::load`] only once an earlier session for the path has saved
    /// and is gone: what is made in that one later would be missing here, and
    /// the next save would remove it. Highlights and notes made in this session
    /// before `keep_in` are lost too: `saved` takes their place.
    pub fn keep_in(&mut self, store: Store, mut slot: Slot, saved: Option<DocState>) {
        store.wake_on_failure(&mut slot, self.wake.clone());
        // Not under its own name yet, as that says nothing of the places.
        let unnamed = slot.goes_by_name();
        self.saving = Some(Saving {
            store,
            slot,
            was_saved: saved.is_some(),
            saved: saved.clone().filter(|_| !unnamed),
            changed: None,
            on_hold: false,
            failed: false,
            told: false,
            warned: false,
            unqueued: None,
        });
        self.start_from(saved);
    }

    /// The document at the path is another now, which was moved there: takes
    /// what is kept for that, `moved`, and gives it to the app. `key` is that
    /// of the document as it is. Comes after [`replace`](Self::replace) with
    /// [`Change::Other`]. What the old one had is to be on disk before `moved`
    /// was looked for: see [`Store::take`]. `None` without a store.
    pub fn restore_moved(&mut self, moved: Moved, key: DocKey) -> Option<DocState> {
        let saving = self.saving.as_mut()?;
        let (slot, state) = saving.store.take(&saving.slot, moved, key);
        saving.slot = slot;
        // The app may have more to save with it, such as its window.
        saving.saved = None;
        saving.changed = None;
        saving.unqueued = None;
        saving.was_saved = true;
        saving.on_hold = false;
        saving.failed = false;
        saving.told = false;
        self.start_from(Some(state.clone()));
        Some(state)
    }

    /// Starts from `state`, or from nothing for a new document.
    fn start_from(&mut self, mut state: Option<DocState>) {
        let Some(Saving { slot, .. }) = &mut self.saving else {
            return;
        };
        let annotations = (state.as_mut())
            .map(|state| std::mem::take(&mut state.annotations))
            .unwrap_or_default();
        if let Some(view) = state.as_mut().map(|state| &mut state.view) {
            // What isn't a number never equals itself: the document would look
            // changed at each call, and the timed save would never come.
            for v in [&mut view.centre.x, &mut view.centre.y] {
                *v = if v.is_finite() { *v } else { 0.0 };
            }
            if !view.scale.is_finite() {
                view.scale = 1.0;
            }
        }
        self.state = state;
        // Older noidos never looked for highlights in text that reflows.
        // First, as it changes what the slot says of the rest.
        let old_places = self.locations.reflows() && slot.distrust_name();
        let saved = Saved {
            annotations,
            // Any other is not to have all of its text read.
            edited: slot.edited(),
            // Only if one of these can be read now is there more to find.
            unread: slot.unread_pages().to_vec(),
            old_places,
        };
        self.restore(saved);
    }

    /// What is to be saved beside the highlights and notes; those in `state`
    /// are ignored. An app gives back what it has no use for as it got it from
    /// [`state`](Self::state), so that it isn't lost.
    pub fn set_state(&mut self, mut state: DocState) {
        state.annotations = Vec::new();
        self.state = Some(state);
    }

    /// What was read for the document, or [set](Self::set_state) last, without
    /// its highlights and notes. `None` for a new document until it is set:
    /// its highlights are saved all the same.
    pub fn state(&self) -> Option<&DocState> {
        self.state.as_ref()
    }

    /// All that is to be saved now; `None` for a new document that nothing was
    /// done to.
    fn to_keep(&self) -> Option<DocState> {
        let annotations = self.to_save();
        let was_saved = self.was_saved();
        if self.state.is_none() && annotations.is_empty() && !was_saved {
            return None;
        }
        Some(DocState {
            annotations,
            ..self.state.clone().unwrap_or_default()
        })
    }

    /// Where the document is saved, unless nothing is to be saved now.
    fn active(&mut self) -> Option<&mut Saving> {
        self.saving.as_mut().filter(|saving| !saving.on_hold)
    }

    /// Saves what has changed once nothing has changed for [`SAVE_DELAY`].
    /// Gives the seconds until it is to be called again, if it is. `now` is in
    /// seconds, by any clock that never goes back.
    ///
    /// Call it after each change too: the delay counts from the call that
    /// first sees the change. A save that failed is tried again.
    pub fn save_settled(&mut self, now: f64) -> Option<f64> {
        self.active()?.take_in_failure();
        // Quotes are left to the text thread. One filled in here would put its
        // answer out of date, and a long search would start again.
        let state = self.to_keep()?;
        self.active()?.update(state, now)
    }

    /// Queues what isn't saved, the note being written included. It doesn't
    /// wait for the disk.
    pub fn save(&mut self) {
        let Some(saving) = self.active() else {
            return;
        };
        saving.take_in_failure();
        // The app may end before the text thread gets to them.
        self.quote_at_hand();
        let Some(state) = self.to_keep() else {
            return;
        };
        if let Some(saving) = self.active()
            && saving.saved.as_ref() != Some(&state)
        {
            saving.save(state);
        }
    }

    /// Waits until the last save is on disk, but for no longer than `limit`: a
    /// save that takes longer goes on. Changes made since the last
    /// [`save`](Self::save) are not part of it. `Ok` also for a session that
    /// isn't saved, see [`store`](Self::store), and between two documents:
    /// after [`Change::Other`] until [`keep_in`](Self::keep_in) or
    /// [`restore_moved`](Self::restore_moved).
    ///
    /// To wait without the session, as when it is behind a lock, clone its
    /// [`store`](Self::store) and [`slot`](Self::slot) and call
    /// [`Store::wait_written`].
    pub fn wait_saved(&self, limit: Duration) -> Result<(), NotSaved> {
        let Some(saving) = self.saving.as_ref().filter(|saving| !saving.on_hold) else {
            return Ok(());
        };
        let written = match saving.store.wait_written(&saving.slot, limit) {
            Err(Unwritten::NoAnswer) => Err(Unwritten::NoAnswer),
            written => saving.unqueued.clone().map_or(written, Err),
        };
        written.map_err(|why| NotSaved {
            why,
            loses_work: self.loses_work(),
        })
    }

    /// [`save`](Self::save), and then [`wait_saved`](Self::wait_saved): for
    /// before the app may be ended.
    pub fn save_and_wait(&mut self, limit: Duration) -> Result<(), NotSaved> {
        self.save();
        self.wait_saved(limit)
    }

    /// Whether closing now would lose highlights, notes, pins or turned pages,
    /// as they are not on disk.
    pub fn loses_work(&self) -> bool {
        let saving = self.saving.as_ref().filter(|saving| !saving.on_hold);
        saving
            .zip(self.to_keep())
            .is_some_and(|(saving, state)| saving.store.loses_work(&saving.slot, &state))
    }

    /// Where the document is saved, for what isn't of one document: the recent
    /// files, or a wait for all saves. `None` for one that isn't saved.
    pub fn store(&self) -> Option<&Store> {
        self.saving.as_ref().map(|saving| &saving.store)
    }

    /// What the document is known by; `None` for one that isn't saved.
    pub fn key(&self) -> Option<&DocKey> {
        self.saving.as_ref().map(|saving| saving.slot.key())
    }

    /// Where in the [`store`](Self::store) the document is, to ask that about
    /// it; `None` for one that isn't saved.
    pub fn slot(&self) -> Option<&Slot> {
        self.saving.as_ref().map(|saving| &saving.slot)
    }

    /// Whether anything was saved for the document, at an earlier time or
    /// since it was opened.
    pub fn was_saved(&self) -> bool {
        self.saving.as_ref().is_some_and(|saving| saving.was_saved)
    }

    /// Readies saving for `change`, before the highlights are looked for in
    /// the new text.
    pub(crate) fn before_saves(&mut self, change: Change) {
        if matches!(change, Change::Other) {
            self.state = None;
        }
        let Some(saving) = &mut self.saving else {
            return;
        };
        match change {
            Change::LaidOut => {}
            Change::Edited(key) => {
                saving.store.rekey(&mut saving.slot, key);
                // Also under the same key: it is saved though nothing else is
                // new.
                saving.slot.set_unanchored();
                saving.saved = None;
            }
            Change::Other => saving.on_hold = true,
        }
    }

    /// Has the slot note how far the text was searched for the highlights, if
    /// that is new.
    pub(crate) fn note_searched(&mut self) {
        if self.active().is_none() {
            return;
        }
        let searched = self.take_searched();
        let Some((saving, searched)) = self.active().zip(searched) else {
            return;
        };
        match searched {
            Searched::NothingToFind => saving.slot.set_anchored(),
            Searched::Read { unread } => {
                if saving.slot.set_searched(unread) {
                    // Saved also if none moved, or each opening would look for
                    // them again.
                    saving.saved = None;
                }
            }
        }
    }

    /// Whether a save failed that the app is to be told of.
    pub(crate) fn take_save_failure(&mut self) -> bool {
        let Some(saving) = self.active() else {
            return false;
        };
        saving.take_in_failure();
        std::mem::take(&mut saving.failed)
    }
}

/// For the tests of the apps.
#[cfg(any(test, feature = "test-util"))]
impl Session {
    pub fn slot_mut(&mut self) -> Option<&mut Slot> {
        self.saving.as_mut().map(|saving| &mut saving.slot)
    }

    /// Whether nothing has changed since what was read or saved last.
    pub fn is_saved(&self) -> bool {
        let saved = self.saving.as_ref().map(|saving| &saving.saved);
        saved.is_some_and(|saved| *saved == self.to_keep())
    }

    /// Saves nothing from now on.
    pub fn stop_saving(&mut self) {
        self.saving = None;
    }

    /// Looks for the highlights as if the text had been there when the
    /// document was opened.
    pub fn start_again(&mut self) {
        let annotations = self.annotations().items().to_vec();
        let state = self.state.take();
        self.start_from(Some(DocState {
            annotations,
            ..DocState::default()
        }));
        self.state = state;
    }

    /// What would be saved now, with the highlights and notes.
    pub fn whole_state(&self) -> Option<DocState> {
        self.to_keep()
    }

    /// Has the highlights in text that is at hand get their quotes now.
    pub fn fill_quotes(&mut self) {
        self.quote_at_hand();
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc;
    use std::thread;

    use noido_core::{AnnotationId, Caret, HighlightColour, Location, Pins, Record};
    use noido_state::Pagelet;

    use super::*;
    use crate::Stepped;
    use crate::testing::{HANG, Kept, Lines, Open, an_edit, reading, until};

    fn mark(s: &mut Open, word: &str) -> AnnotationId {
        let pages = s.lines.pages.iter().map(|lines| lines.join("\n"));
        let mut found = pages.enumerate().filter_map(|(page, text)| {
            let start = text[..text.find(word)?].chars().count();
            let at = |char| Caret { page, char };
            Some((at(start), at(start + word.chars().count())))
        });
        let (a, b) = found.next().expect("the word is there");
        s.add_highlight(a, b, HighlightColour::Yellow)
            .expect("it is on text")
    }

    /// Takes in answers until nothing is looked for.
    fn settle(s: &mut Open) {
        loop {
            until(s, |s| s.has_found() || !s.is_looking());
            if !s.has_found() {
                return;
            }
            s.apply_found();
        }
    }

    /// The notes there are, in the order of the text; an empty one for a
    /// highlight without.
    fn notes(s: &Session) -> Vec<String> {
        let note = |a: &noido_core::Annotation| a.note.as_ref().map(|note| note.text.clone());
        let list = s.list().into_iter();
        list.map(|listed| note(listed.annotation).unwrap_or_default())
            .collect()
    }

    /// Whether the highlights are still to be looked for since an edit.
    fn is_edited(s: &Session) -> bool {
        s.slot().unwrap().edited()
    }

    fn at(char: usize) -> Location {
        Location { part: 0, char }
    }

    /// Has the timed save come, a while after a change.
    fn let_it_settle(s: &mut Open, from: f64) -> Option<f64> {
        let left = s.save_settled(from).expect("nothing to save");
        s.save_settled(from + left)
    }

    fn pinned() -> DocState {
        DocState {
            pins: Pins::from_sorted([1]),
            ..DocState::default()
        }
    }

    const PAGE: &str = "a cat sat";

    /// Has the text of the first page at hand.
    fn put_page(s: &mut Open) {
        let text = noido_text::testing::page(&[PAGE]);
        s.put_text(0, Arc::new(noido_text::PageText::new(text)));
    }

    // What is saved.

    #[test]
    fn a_change_is_saved_once_nothing_has_changed_for_a_moment() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        mark(&mut s, "cat");
        settle(&mut s);
        assert_eq!(s.save_settled(10.0), Some(SAVE_DELAY));
        assert_eq!(s.save_settled(11.0), Some(SAVE_DELAY - 1.0));
        // Another change, and the time starts anew.
        mark(&mut s, "sat");
        settle(&mut s);
        assert_eq!(s.save_settled(11.5), Some(SAVE_DELAY));
        assert_eq!(s.wait_saved(HANG), Ok(()));
        assert_eq!(notes(&kept.next_start(&engine)).len(), 0, "too early");
        // To hear how it went.
        assert_eq!(s.save_settled(11.5 + SAVE_DELAY), Some(SAVE_DELAY));
        assert_eq!(s.wait_saved(HANG), Ok(()));
        assert_eq!(notes(&kept.next_start(&engine)).len(), 2);
    }

    /// The one call of an app that leaves all of it to the session.
    #[test]
    fn an_update_saves_what_is_due() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        mark(&mut s, "cat");
        settle(&mut s);
        assert_eq!(s.update(0.0).save_in, Some(SAVE_DELAY));
        assert_eq!(s.update(SAVE_DELAY).save_in, Some(SAVE_DELAY));
        assert_eq!(s.wait_saved(HANG), Ok(()));
        assert_eq!(s.update(SAVE_DELAY + 1.0).save_in, None);
        assert_eq!(notes(&kept.next_start(&engine)).len(), 1);
    }

    #[test]
    fn nothing_is_saved_again_without_a_change() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        assert_eq!(s.save_settled(0.0), None, "there is nothing yet");
        mark(&mut s, "cat");
        settle(&mut s);
        let_it_settle(&mut s, 1.0);
        assert_eq!(s.wait_saved(HANG), Ok(()));
        assert_eq!(s.save_settled(9.0), None);
        let mut again = kept.next_start(&engine);
        settle(&mut again);
        assert_eq!(again.save_settled(0.0), None);
    }

    #[test]
    fn a_note_being_written_is_there_at_the_next_start() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        s.begin_note_at(at(2));
        s.write_text("half a th");
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        assert!(s.draft().is_some(), "it is still being written");
        assert_eq!(notes(&kept.next_start(&engine)), ["half a th"]);
    }

    /// Each of these finishes the note, and says nothing of that.
    #[test]
    fn a_note_finished_by_another_call_is_saved() {
        type Finishes = fn(&mut Open, AnnotationId);
        let finishes: [(&str, Finishes, &[&str]); 4] = [
            (
                "begin_note",
                |s, id| assert!(s.begin_note(id)),
                &["", "new"],
            ),
            ("begin_note_at", |s, _| s.begin_note_at(at(0)), &["", "new"]),
            // The note was the last change.
            (
                "undo",
                |s, _| assert!(matches!(s.undo(), Stepped::Changed(_))),
                &[""],
            ),
            (
                "redo",
                |s, _| assert_eq!(s.redo(), Stepped::Nothing),
                &["", "new"],
            ),
        ];
        for (name, finish, expected) in finishes {
            let kept = Kept::new();
            let engine = Lines::new(&[PAGE]);
            let mut s = kept.open(&engine);
            let cat = mark(&mut s, "cat");
            s.begin_note_at(at(6));
            s.write_text("ne");
            settle(&mut s);
            assert_eq!(s.save_and_wait(HANG), Ok(()));
            s.write_text("new");
            finish(&mut s, cat);
            settle(&mut s);
            let_it_settle(&mut s, 0.0);
            assert_eq!(s.wait_saved(HANG), Ok(()));
            assert_eq!(notes(&kept.next_start(&engine)), expected, "{name}");
        }
    }

    #[test]
    fn a_note_that_was_saved_and_then_dropped_is_not_there_at_the_next_start() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        s.begin_note_at(at(2));
        s.write_text("no");
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        s.drop_note();
        let_it_settle(&mut s, 0.0);
        assert_eq!(s.wait_saved(HANG), Ok(()));
        assert!(notes(&kept.next_start(&engine)).is_empty());
    }

    #[test]
    fn a_finished_search_is_saved_though_no_highlight_moved() {
        let kept = Kept::new();
        let mut s = kept.open(&Lines::new(&[PAGE]));
        mark(&mut s, "cat");
        settle(&mut s);
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        // Edited behind it.
        let edited = Lines::new(&[PAGE, "a dog"]);
        let mut s = kept.next_start(&edited);
        assert!(is_edited(&s), "not looked for after an edit");
        let before = s.annotations().items().to_vec();
        settle(&mut s);
        assert_eq!(s.annotations().items(), before);
        let_it_settle(&mut s, 0.0);
        assert_eq!(s.wait_saved(HANG), Ok(()));
        assert!(!is_edited(&kept.next_start(&edited)), "looked for again");
    }

    #[test]
    fn a_highlight_gets_its_quote_before_the_last_save() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        // The text thread is too late.
        engine.hold(true);
        let cat = mark(&mut s, "cat");
        assert!(s.annotations().get(cat).unwrap().quote.is_none());
        put_page(&mut s);
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        engine.hold(false);
        let next = kept.next_start(&Lines::new(&[PAGE]));
        let quote = next.annotations().items()[0].quote.clone();
        assert_eq!(quote.expect("no quote").exact, "cat");
    }

    /// A quote that it filled in would put the answer under way out of date.
    #[test]
    fn a_timed_save_does_not_start_the_search_for_highlights_again() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        engine.hold(true);
        let cat = mark(&mut s, "cat");
        put_page(&mut s);
        let_it_settle(&mut s, 0.0);
        assert!(s.annotations().get(cat).unwrap().quote.is_none());
        engine.hold(false);
        until(&mut s, Session::has_found);
        assert!(s.apply_found().changed, "the answer was no longer good");
        assert!(!s.is_looking());
    }

    #[test]
    fn state_that_the_app_has_no_use_for_is_saved_unchanged() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        let state = DocState {
            pagelet: Some(Pagelet {
                x: 1.0,
                y: 2.0,
                width: 3.0,
                page: None,
            }),
            ..pinned()
        };
        s.set_state(state.clone());
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        // An app that knows of highlights only.
        let mut s = kept.next_start(&engine);
        assert_eq!(s.state(), Some(&state));
        mark(&mut s, "cat");
        // The highlights are not the app's to give.
        let whole = s.whole_state().unwrap();
        s.set_state(whole);
        assert_eq!(s.state(), Some(&state));
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        let s = kept.next_start(&engine);
        assert_eq!(s.state(), Some(&state));
        assert_eq!(s.annotations().items().len(), 1);
    }

    #[test]
    fn highlights_are_saved_for_an_app_that_gives_no_state() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        assert_eq!(s.state(), None);
        assert!(!s.was_saved());
        let cat = mark(&mut s, "cat");
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        assert!(s.was_saved());
        let mut next = kept.next_start(&engine);
        assert_eq!(next.state(), Some(&DocState::default()));
        assert!(next.was_saved());
        // The last one is removed on disk too.
        assert!(s.remove(cat));
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        next = kept.next_start(&engine);
        assert!(next.annotations().items().is_empty());
    }

    // Waiting.

    #[test]
    fn save_and_wait_with_nothing_to_save_returns_while_another_document_hangs() {
        let kept = Kept::new();
        let mut s = kept.open(&Lines::new(&[PAGE]));
        mark(&mut s, "cat");
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        let other = DocKey::of(b"b", Path::new("/papers/b.md"));
        let (slot, _) = kept.store.load(other);
        kept.store.hold();
        kept.store.save(&slot, &pinned()).unwrap();
        assert_eq!(s.save_and_wait(Duration::ZERO), Ok(()));
        kept.store.release();
    }

    #[test]
    fn save_and_wait_waits_for_a_save_that_is_queued() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        kept.store.hold();
        mark(&mut s, "cat");
        s.save();
        let late = s.save_and_wait(Duration::ZERO).unwrap_err();
        assert_eq!(late.why, Unwritten::NoAnswer);
        kept.store.release();
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        assert_eq!(notes(&kept.next_start(&engine)).len(), 1);
    }

    /// Has the saves of `kept` fail, until the file it gives is removed.
    fn blocked(kept: &Kept) -> std::path::PathBuf {
        let docs = kept.dir.path().join("docs");
        fs::write(&docs, "not a directory").unwrap();
        docs
    }

    #[test]
    fn a_save_that_fails_says_why_and_whether_work_is_lost() {
        let kept = Kept::new();
        let mut s = kept.open(&Lines::new(&[PAGE]));
        let docs = blocked(&kept);
        s.set_state(DocState::default());
        let failed = s.save_and_wait(HANG).unwrap_err();
        assert!(matches!(failed.why, Unwritten::Failed { .. }), "{failed:?}");
        assert!(!failed.loses_work, "only the place");
        assert!(!s.loses_work());
        mark(&mut s, "cat");
        assert!(s.save_and_wait(HANG).unwrap_err().loses_work);
        assert!(s.loses_work());
        fs::remove_file(docs).unwrap();
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        assert!(!s.loses_work());
        s.begin_note_at(at(0));
        s.write_text("more");
        assert!(s.loses_work(), "a note being written");
    }

    #[test]
    fn a_save_that_takes_too_long_goes_on() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        kept.store.hold();
        mark(&mut s, "cat");
        let late = NotSaved {
            why: Unwritten::NoAnswer,
            loses_work: true,
        };
        assert_eq!(s.save_and_wait(Duration::ZERO), Err(late));
        drop(s);
        kept.store.release();
        kept.store.flush();
        assert_eq!(notes(&kept.next_start(&engine)).len(), 1);
    }

    #[test]
    fn a_failed_save_is_tried_again_and_told_once_until_one_lands() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        let mut now = 0.0;
        // A timed save, and whether a failure is told after it.
        let mut save = |s: &mut Open| {
            now += 10.0;
            let left = s.save_settled(now).expect("not tried again");
            s.save_settled(now + left);
            let _ = s.wait_saved(HANG);
            [s.receive().save_failed, s.receive().save_failed]
        };
        for round in 0..2 {
            let docs = blocked(&kept);
            mark(&mut s, ["cat", "sat"][round]);
            settle(&mut s);
            assert_eq!(save(&mut s), [true, false], "{round}");
            assert_eq!(save(&mut s), [false, false], "{round}: still full");
            fs::remove_file(docs).unwrap();
            assert_eq!(save(&mut s), [false, false], "{round}: it landed");
            assert_eq!(notes(&kept.next_start(&engine)).len(), round + 1);
            fs::remove_dir_all(kept.dir.path().join("docs")).unwrap();
        }
    }

    /// Whichever call hears of it first, `receive` tells it.
    #[test]
    fn a_failure_heard_of_by_the_next_save_is_still_told() {
        let kept = Kept::new();
        let mut s = kept.open(&Lines::new(&[PAGE]));
        blocked(&kept);
        mark(&mut s, "cat");
        assert!(s.save_and_wait(HANG).is_err());
        s.save_settled(0.0);
        s.save();
        assert!(s.receive().save_failed);
    }

    #[test]
    fn a_session_can_be_dropped_while_its_save_is_queued() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        kept.store.hold();
        mark(&mut s, "cat");
        s.save();
        // It would hang here if it waited.
        drop(s);
        kept.store.release();
        kept.store.flush();
        assert_eq!(notes(&kept.next_start(&engine)).len(), 1);
    }

    #[test]
    fn a_wake_for_a_failed_save_comes_from_another_thread() {
        let kept = Kept::new();
        blocked(&kept);
        let engine = Lines::new(&[PAGE]);
        let (woke, wakes) = mpsc::channel();
        let wake = move || {
            let _ = woke.send(thread::current().id());
        };
        let mut s = Session::new(1, Arc::default(), Arc::new(wake));
        let (slot, saved) = kept.store.load(engine.key());
        s.keep_in(kept.store.clone(), slot, saved);
        s.set_state(pinned());
        s.save();
        let by = wakes.recv_timeout(HANG).expect("not woken");
        assert_ne!(by, thread::current().id());
        assert!(s.receive().save_failed);
    }

    // Another version, another document.

    #[test]
    fn an_edit_before_the_highlights_are_found_has_them_looked_for_at_the_next_start() {
        let kept = Kept::new();
        let mut s = kept.open(&Lines::new(&[PAGE]));
        mark(&mut s, "cat");
        settle(&mut s);
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        let held = Lines::new(&["a cow", PAGE]);
        held.hold(true);
        s.edit_to(&held);
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        held.hold(false);
        let mut next = kept.next_start(&Lines::new(&["a cow", PAGE]));
        assert!(is_edited(&next), "taken for found");
        settle(&mut next);
        assert_eq!(next.list()[0].page, Some(1));
    }

    /// The answer is about a note that is gone, and nothing else is asked.
    #[test]
    fn a_note_dropped_while_it_is_looked_for_leaves_nothing_to_look_for() {
        let kept = Kept::new();
        let mut s = kept.open(&Lines::new(&[PAGE]));
        s.begin_note_at(at(2));
        s.write_text("no");
        settle(&mut s);
        let held = Lines::new(&["a cow", PAGE]);
        held.hold(true);
        s.edit_to(&held);
        assert!(s.is_looking() && is_edited(&s));
        s.drop_note();
        held.hold(false);
        settle(&mut s);
        assert!(!is_edited(&s));
    }

    #[test]
    fn an_edit_is_saved_under_the_new_key_though_nothing_else_changed() {
        let kept = Kept::new();
        let mut s = kept.open(&Lines::new(&[PAGE]));
        mark(&mut s, "cat");
        settle(&mut s);
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        let edited = Lines::new(&[PAGE, "a dog"]);
        s.edit_to(&edited);
        assert_eq!(s.key().unwrap().hex(), edited.key().hex());
        settle(&mut s);
        let_it_settle(&mut s, 0.0);
        assert_eq!(s.wait_saved(HANG), Ok(()));
        assert!(!is_edited(&kept.next_start(&edited)), "looked for again");
    }

    #[test]
    fn an_edit_is_saved_also_when_there_is_nothing_to_look_for() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        s.set_state(pinned());
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        s.edit_to(&Lines::new(&["a dog"]));
        assert!(s.save_settled(0.0).is_some());
    }

    /// Edited there and back between two looks at the file.
    #[test]
    fn an_edit_under_the_same_key_has_the_highlights_looked_for() {
        let kept = Kept::new();
        let mut s = kept.open(&Lines::new(&[PAGE]));
        mark(&mut s, "cat");
        settle(&mut s);
        let same = Lines::new(&[PAGE]);
        same.hold(true);
        s.edit_to(&same);
        assert!(is_edited(&s));
        same.hold(false);
    }

    /// Makes of the state of `engine` one from before noido kept in it which
    /// text the places are in: only the name of the file says that.
    fn make_old(kept: &Kept, engine: &Lines) {
        kept.store.flush();
        let docs = kept.dir.path().join("docs");
        let new = docs.join(engine.key().file_name());
        let text = fs::read_to_string(&new).unwrap();
        let kept = |line: &&str| !line.starts_with("anchored_in") && !line.starts_with("contents");
        let text: Vec<&str> = text.lines().filter(kept).collect();
        fs::remove_file(new).unwrap();
        let old = docs.join(format!("{}.toml", engine.key().hex()));
        fs::write(old, text.join("\n")).unwrap();
    }

    #[test]
    fn a_state_under_an_old_name_is_saved_anew() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        s.set_state(pinned());
        s.save();
        make_old(&kept, &engine);
        let mut s = kept.next_start(&engine);
        assert_eq!(s.state().unwrap().pins, pinned().pins);
        assert!(s.was_saved() && s.save_settled(0.0).is_some());
    }

    /// Older noidos never looked for them there after an edit.
    #[test]
    fn highlights_from_an_older_noido_are_looked_for_in_text_that_reflows() {
        let kept = Kept::new();
        let story = ["a cat sat", "a dog ran"];
        let engine = Lines::flowing(&story, 1);
        let mut s = kept.open(&engine);
        mark(&mut s, "dog");
        settle(&mut s);
        s.save();
        make_old(&kept, &engine);
        let s = kept.next_start(&engine);
        assert!(is_edited(&s) && s.is_looking());
    }

    #[test]
    fn a_page_that_could_not_be_read_is_searched_at_the_next_start() {
        let kept = Kept::new();
        let mut s = kept.open(&Lines::new(&[PAGE]));
        mark(&mut s, "cat");
        settle(&mut s);
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        let mut moved = vec!["a cow"; 40];
        moved.push(PAGE);
        let mut broken = Lines::new(&moved);
        broken.unreadable = Some(40);
        let mut s = kept.next_start(&broken);
        settle(&mut s);
        assert_eq!(s.list()[0].page, None);
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        // While it still can't, the others are not searched again.
        broken.reads.store(0, Ordering::SeqCst);
        let mut s = kept.next_start(&broken);
        settle(&mut s);
        assert_eq!(s.list()[0].page, None);
        let reads = broken.reads.load(Ordering::SeqCst);
        assert!(reads < 40, "{reads} pages read");
        let mut s = kept.next_start(&Lines::new(&moved));
        settle(&mut s);
        assert_eq!(s.list()[0].page, Some(40));
    }

    #[test]
    fn a_new_layout_does_not_count_as_an_edit() {
        let kept = Kept::new();
        let story = ["a cat sat", "a dog ran", "a cow ate"];
        let mut s = kept.open(&Lines::flowing(&story, 2));
        mark(&mut s, "dog");
        settle(&mut s);
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        s.change_to(&Lines::flowing(&story, 1), Change::LaidOut);
        settle(&mut s);
        assert_eq!(s.save_settled(0.0), None, "something to save");
    }

    #[test]
    fn nothing_is_saved_between_two_documents() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut s = kept.open(&engine);
        s.set_state(pinned());
        mark(&mut s, "cat");
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        s.change_to(&Lines::new(&["a dog"]), Change::Other);
        assert_eq!(s.state(), None);
        assert_eq!(s.save_settled(0.0), None);
        assert_eq!(s.save_settled(10.0), None);
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        assert!(!s.loses_work());
        assert_eq!(notes(&kept.next_start(&engine)).len(), 1);
    }

    #[test]
    fn a_document_that_was_moved_here_is_saved_here_though_all_is_the_same() {
        let kept = Kept::new();
        let new = Lines::new(&["a dog"]);
        let contents = format!("{:?}", new.pages);
        let from = DocKey::of(contents.as_bytes(), Path::new("/papers/b.md"));
        let (slot, _) = kept.store.load(from);
        kept.store.save(&slot, &pinned()).unwrap();
        let mut s = kept.open(&Lines::new(&[PAGE]));
        s.set_state(pinned());
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        let moved = kept.store.finder().moved_here(&new.key());
        s.change_to(&new, Change::Other);
        s.restore_moved(moved.expect("not found"), new.key());
        // Else a write under way would be what it waits for.
        kept.store.flush();
        assert!(s.save_settled(0.0).is_some());
    }

    #[test]
    fn a_document_that_was_moved_here_comes_with_its_own_notes() {
        let kept = Kept::new();
        let (old, new) = (Lines::new(&[PAGE]), Lines::new(&["a dog"]));
        // The new one has a pin, at a path that is gone.
        let from = DocKey::of(
            format!("{:?}", new.pages).as_bytes(),
            Path::new("/papers/b.md"),
        );
        let (slot, _) = kept.store.load(from);
        kept.store.save(&slot, &pinned()).unwrap();
        let mut s = kept.open(&old);
        mark(&mut s, "cat");
        settle(&mut s);
        assert_eq!(s.save_and_wait(HANG), Ok(()));

        let moved = kept.store.finder().moved_here(&new.key());
        s.change_to(&new, Change::Other);
        let state = s.restore_moved(moved.expect("not found"), new.key());
        assert_eq!(state.unwrap().pins, pinned().pins);
        assert_eq!(s.state().unwrap().pins, pinned().pins);
        assert_eq!(s.key().unwrap().hex(), new.key().hex());
        assert!(s.annotations().items().is_empty());
        mark(&mut s, "dog");
        settle(&mut s);
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        let next = kept.next_start(&new);
        assert_eq!(next.state().unwrap().pins, pinned().pins);
        assert_eq!(next.annotations().items().len(), 1);
        // And those of the old one are kept for when it is back.
        let back = kept.next_start(&old);
        assert_eq!(back.state().unwrap().pins, Pins::default());
        assert_eq!(back.annotations().items().len(), 1);
    }

    #[test]
    fn a_session_without_a_store_saves_nothing_and_says_that_all_is_well() {
        let mut s = reading(&Lines::new(&[PAGE]));
        mark(&mut s, "cat");
        assert_eq!(s.save_settled(0.0), None);
        assert_eq!(s.save_and_wait(HANG), Ok(()));
        assert!(!s.loses_work() && !s.was_saved());
        assert!(s.store().is_none() && s.key().is_none());
        assert!(!s.receive().save_failed);
    }

    // Ids and dates.

    /// Has the clock of `s` say what is in the cell returned.
    fn clock(s: &mut Open, now: u64) -> Arc<AtomicU64> {
        let clock = Arc::new(AtomicU64::new(now));
        let time = clock.clone();
        s.set_clock(move || time.load(Ordering::SeqCst));
        clock
    }

    fn record(s: &Session, id: AnnotationId) -> Record {
        s.annotations().get(id).unwrap().record.clone()
    }

    fn dates(record: &Record) -> (Option<u64>, Option<u64>) {
        (record.created, record.changed)
    }

    #[test]
    fn what_is_made_gets_an_id_and_dates() {
        let mut s = reading(&Lines::new(&[PAGE]));
        let clock = clock(&mut s, 10);
        let highlight = mark(&mut s, "cat");
        s.begin_note_at(at(2));
        clock.store(12, Ordering::SeqCst);
        s.write_text("one");
        clock.store(15, Ordering::SeqCst);
        let note = s.finish_note().added.unwrap();
        let (highlight, note) = (record(&s, highlight), record(&s, note));
        assert_eq!(dates(&highlight), (Some(10), Some(10)));
        assert_eq!(
            dates(&note),
            (Some(10), Some(12)),
            "not when it was finished"
        );
        let ids = [highlight.id.unwrap(), note.id.unwrap()];
        assert_ne!(ids[0], ids[1]);
        for id in ids {
            let id = uuid::Uuid::parse_str(&id).unwrap();
            assert_eq!(id.get_version_num(), 4);
        }
    }

    #[test]
    fn each_change_sets_its_date() {
        let mut s = reading(&Lines::new(&[PAGE]));
        let clock = clock(&mut s, 10);
        let id = mark(&mut s, "cat");
        let first = record(&s, id);
        type Step = fn(&mut Open, AnnotationId);
        let steps: [Step; 8] = [
            |s, id| assert!(s.set_colour(id, HighlightColour::Green)),
            |s, id| {
                let caret = |char| Caret { page: 0, char };
                assert!(s.resize(id, caret(2), caret(9)));
            },
            |s, id| {
                s.begin_note(id);
                s.write_text("one");
                assert!(s.finish_note().changed);
            },
            |s, id| assert!(s.remove_note(id)),
            |s, id| assert_eq!(s.undo(), Stepped::Changed(id)),
            |s, id| assert_eq!(s.redo(), Stepped::Changed(id)),
            |s, id| {
                assert!(s.remove(id));
                assert_eq!(s.undo(), Stepped::Changed(id));
            },
            |s, id| {
                s.begin_note(id);
                s.write_text("two");
                assert_eq!(s.undo(), Stepped::Changed(id), "the note is finished first");
            },
        ];
        for (now, step) in (20..).zip(steps) {
            clock.store(now, Ordering::SeqCst);
            settle(&mut s);
            step(&mut s, id);
            let expected = Record {
                changed: Some(now),
                ..first.clone()
            };
            assert_eq!(record(&s, id), expected, "at {now}");
        }
        // None was asked about before it had its dates: one answer will do.
        until(&mut s, |s| s.has_found() || !s.is_looking());
        s.apply_found();
        assert!(!s.is_looking());
    }

    #[test]
    fn a_note_opened_and_left_alone_keeps_its_date() {
        let mut s = reading(&Lines::new(&[PAGE]));
        let clock = clock(&mut s, 10);
        s.begin_note_at(at(2));
        s.write_text("one");
        let id = s.finish_note().added.unwrap();
        clock.store(20, Ordering::SeqCst);
        s.begin_note(id);
        s.write_text("one");
        s.finish_note();
        assert_eq!(dates(&record(&s, id)), (Some(10), Some(10)));
    }

    #[test]
    fn a_change_of_colour_while_a_note_is_written_counts() {
        let mut s = reading(&Lines::new(&[PAGE]));
        let clock = clock(&mut s, 10);
        let id = mark(&mut s, "cat");
        s.begin_note(id);
        s.write_text("one");
        clock.store(20, Ordering::SeqCst);
        s.set_colour(id, HighlightColour::Green);
        clock.store(30, Ordering::SeqCst);
        s.finish_note();
        assert_eq!(dates(&record(&s, id)), (Some(10), Some(20)));
    }

    #[test]
    fn the_colour_of_a_new_note_counts_when_it_changes() {
        let mut s = reading(&Lines::new(&[PAGE]));
        let clock = clock(&mut s, 10);
        s.begin_note_at(at(2));
        s.write_text("one");
        for now in [20, 30] {
            clock.store(now, Ordering::SeqCst);
            s.set_draft_colour(HighlightColour::Green);
        }
        let id = s.finish_note().added.unwrap();
        assert_eq!(dates(&record(&s, id)), (Some(10), Some(20)));
    }

    #[test]
    fn typing_while_the_quote_is_looked_for_asks_nothing_anew() {
        let mut s = reading(&Lines::new(&[PAGE]));
        let clock = clock(&mut s, 10);
        s.begin_note_at(at(2));
        clock.store(20, Ordering::SeqCst);
        s.write_text("one");
        until(&mut s, Session::has_found);
        s.apply_found();
        assert!(!s.is_looking());
    }

    /// A new note, and one that is written on.
    #[test]
    fn a_note_left_open_is_saved_once_and_keeps_its_id() {
        for on_highlight in [false, true] {
            let kept = Kept::new();
            let engine = Lines::new(&[PAGE]);
            let mut s = kept.open(&engine);
            let clock = clock(&mut s, 10);
            if on_highlight {
                let id = mark(&mut s, "cat");
                s.begin_note(id);
            } else {
                s.begin_note_at(at(2));
            }
            settle(&mut s);
            clock.store(11, Ordering::SeqCst);
            s.write_text("one");
            assert!(!s.is_looking(), "typing asks nothing");
            assert_eq!(s.save_settled(1.0), Some(SAVE_DELAY));
            clock.store(13, Ordering::SeqCst);
            s.save_settled(1.0 + SAVE_DELAY);
            assert_eq!(s.wait_saved(HANG), Ok(()));
            clock.store(14, Ordering::SeqCst);
            // An app may say what the text is without a change.
            s.write_text("one");
            assert_eq!(s.save_settled(4.0), None, "it is saved");
            let on_disk = kept.next_start(&engine);
            let on_disk = on_disk.annotations().items()[0].record.clone();
            assert_eq!(dates(&on_disk), (Some(10), Some(11)));
            clock.store(20, Ordering::SeqCst);
            s.finish_note();
            assert_eq!(s.annotations().items()[0].record, on_disk);
            settle(&mut s);
            assert_eq!(s.save_settled(5.0), None);
        }
    }

    #[test]
    fn one_saved_without_an_id_gets_one_for_good() {
        let kept = Kept::new();
        let engine = Lines::new(&[PAGE]);
        let mut old = kept.open(&engine);
        mark(&mut old, "cat");
        mark(&mut old, "sat");
        settle(&mut old);
        let mut state = old.whole_state().unwrap();
        for annotation in &mut state.annotations {
            annotation.record = Record::default();
        }
        kept.store.save(old.slot().unwrap(), &state).unwrap();
        kept.store.flush();
        drop(old);

        let ids = |s: &Session| -> Vec<Record> {
            let items = s.annotations().items().iter();
            items.map(|a| a.record.clone()).collect()
        };
        let mut s = kept.next_start(&engine);
        let given = ids(&s);
        assert!(given[0].id.is_some() && given[1].id.is_some());
        assert_ne!(given[0].id, given[1].id);
        assert!(given.iter().all(|record| dates(record) == (None, None)));
        // Without a change by the reader.
        settle(&mut s);
        let_it_settle(&mut s, 0.0);
        assert_eq!(s.wait_saved(HANG), Ok(()));
        assert_eq!(ids(&kept.next_start(&engine)), given);
    }

    #[test]
    fn a_new_version_of_the_file_changes_no_record() {
        let mut s = reading(&Lines::new(&[PAGE]));
        let clock = clock(&mut s, 10);
        let id = mark(&mut s, "cat");
        let gone = mark(&mut s, "sat");
        settle(&mut s);
        let records = [record(&s, id), record(&s, gone)];
        clock.store(20, Ordering::SeqCst);
        s.change_to(&Lines::new(&["there is a cat"]), an_edit());
        settle(&mut s);
        assert!(s.annotations().get(gone).unwrap().orphaned);
        assert_eq!([record(&s, id), record(&s, gone)], records);
    }
}
