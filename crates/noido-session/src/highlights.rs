//! The highlights and notes of the open document, Undo, and looking for them
//! again when the text has changed.

use std::time::{SystemTime, UNIX_EPOCH};

use noido_core::{
    Anchored, Annotation, AnnotationId, Annotations, Caret, HighlightColour, Location, Note,
    Record, Seconds,
};
use uuid::Uuid;

use crate::draft::{Draft, DraftTarget};
use crate::session::{Change, Reader, Received, Session};
use crate::texts::AtHand;

/// The highlights and notes that were saved, and what is known of them.
#[derive(Debug, Default)]
pub(crate) struct Saved {
    pub(crate) annotations: Vec<Annotation>,
    /// The file was edited since they were last looked for.
    pub(crate) edited: bool,
    /// The pages that could not be read then.
    pub(crate) unread: Vec<usize>,
    /// Their places may be those in other text, as an older noido left them
    /// in text that reflows: `Slot::distrust_name` in noido-state says so.
    pub(crate) old_places: bool,
}

/// What came of finishing a note.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Finished {
    /// Whether the document has another note than before, or one less.
    pub changed: bool,
    /// The note that was made, if it was a new one.
    pub added: Option<AnnotationId>,
}

/// What Undo or Redo did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stepped {
    /// This highlight or note is another now, or gone.
    Changed(AnnotationId),
    Nothing,
    /// The highlights are being looked for, so it isn't known yet which
    /// change is the last that the reader can see.
    /// [`Session::step_waiting`] carries it out.
    Waits,
}

/// What the text thread's answer changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// Some are not as they were: a place, a quote, or whether the text is
    /// there. A list of them is to be shown anew.
    pub changed: bool,
    /// Some have another place now, or none.
    pub relocated: bool,
}

/// How far the text was searched for the highlights: what is saved with them,
/// to know at the next start whether to look for them again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Searched {
    /// There are none, so those made from here on are in this text.
    NothingToFind,
    /// All of it, but for the pages that could not be read.
    Read { unread: Vec<usize> },
}

/// A highlight or note in the list of all.
#[derive(Clone, Copy, Debug)]
pub struct Listed<'a> {
    pub id: AnnotationId,
    /// Its colour, note, quote and place, and whether its text is gone.
    pub annotation: &'a Annotation,
    /// The page it starts on; `None` if its text is gone, or if its place is
    /// on no page of the text as it is now.
    pub page: Option<usize>,
}

/// What [`Session::update`] did.
#[derive(Debug, Default, PartialEq)]
pub struct Updated {
    pub received: Received,
    pub found: Found,
    /// What each Undo or Redo that waited has changed.
    pub stepped: Vec<AnnotationId>,
    /// The seconds until `update` is to be called again for a save, if it is.
    /// It takes the place of what the last `update` gave, also when it is
    /// `None`.
    pub save_in: Option<f64>,
}

/// Tells the time of a change.
struct Clock(Box<dyn Fn() -> Seconds + Send>);

impl Default for Clock {
    fn default() -> Self {
        Self(Box::new(|| {
            let since = SystemTime::now().duration_since(UNIX_EPOCH);
            since.map_or(0, |since| since.as_secs())
        }))
    }
}

impl Clock {
    fn now(&self) -> Seconds {
        (self.0)()
    }
}

/// The highlights of a session.
#[derive(Default)]
pub(crate) struct Highlights {
    list: Annotations,
    draft: Option<Draft>,
    /// What the text thread was last asked, until its answer is put in.
    request: Option<Request>,
    /// For [`Session::take_searched`].
    searched: Option<Searched>,
    clock: Clock,
}

/// A question to the text thread about the highlights.
struct Request {
    /// The list as it was sent. An answer about any other is out of date.
    asked: Vec<Annotation>,
    /// Whether those that moved are searched for in the whole document.
    relocate: bool,
    /// The answer, until the app has it put in.
    answer: Option<Anchored>,
}

impl Highlights {
    /// Takes in an answer about `asked`, unless another one is coming.
    pub(crate) fn answered(&mut self, asked: &[Annotation], answer: Anchored) {
        if let Some(request) = &mut self.request
            && request.asked == asked
        {
            request.answer = Some(answer);
        }
    }

    /// What is looked for in the text: the list, and after it the new note
    /// being written, which isn't in it yet.
    fn to_find(&self) -> Vec<Annotation> {
        let new_spot = self.draft.as_ref().and_then(Draft::spot);
        self.list.items().iter().cloned().chain(new_spot).collect()
    }

    /// Has `change` made to what is known of the new note being written, if
    /// one is.
    fn with_new_spot(&mut self, change: impl FnOnce(&mut Annotation)) {
        if let Some(draft) = &mut self.draft
            && let Some(mut spot) = draft.spot()
        {
            change(&mut spot);
            draft.found(spot);
        }
    }

    /// The text is another: a place without a quote says nothing in it.
    fn contents_changed(&mut self) {
        self.list.contents_changed();
        self.with_new_spot(|spot| spot.old_place = spot.quote.is_none());
    }

    /// The highlight or note that the draft is on, if it is on one.
    fn draft_on(&self) -> Option<AnnotationId> {
        match self.draft.as_ref()?.target {
            DraftTarget::Note(id) => Some(id),
            DraftTarget::NewSpot(_) => None,
        }
    }

    /// Whether finishing the draft changes the document.
    fn draft_changes(&self) -> bool {
        let Some(draft) = &self.draft else {
            return false;
        };
        let now = match draft.target {
            DraftTarget::Note(id) => {
                let Some(annotation) = self.list.get(id) else {
                    return false;
                };
                annotation.note.as_ref().map_or("", |note| &note.text)
            }
            DraftTarget::NewSpot(_) => "",
        };
        draft.text != now
    }

    /// Has the reader's `change` made to the list. What it changed has its id
    /// and its dates at once: a question to the text thread has them too, and
    /// an answer about others would be out of date.
    fn change<T>(&mut self, change: impl FnOnce(&mut Annotations) -> T) -> T {
        let done = change(&mut self.list);
        self.list.stamp(self.clock.now(), new_id);
        done
    }

    fn finish(&mut self) -> Finished {
        let draft = self.draft.take();
        draft.map_or_else(Finished::default, |draft| finish(draft, &mut self.list))
    }
}

/// An id for a highlight or note that has none.
fn new_id() -> String {
    Uuid::new_v4().to_string()
}

/// Puts `draft` into `list` as one change. Its dates are those of the writing:
/// by the time of each save, a note left open would never be as it was saved.
fn finish(draft: Draft, list: &mut Annotations) -> Finished {
    let mut written = draft.written;
    let finished = match draft.target {
        DraftTarget::Note(id) => {
            // It may have got another colour since.
            let changed = list.get(id).and_then(|a| a.record.changed);
            written = written.max(changed.unwrap_or(0));
            Finished {
                changed: list.set_note_text(id, &draft.text),
                added: None,
            }
        }
        DraftTarget::NewSpot(_) => {
            let spot = draft.spot().filter(|_| !draft.text.is_empty());
            let added = spot.and_then(|spot| {
                list.add(Annotation {
                    colour: draft.colour,
                    note: Some(Note::new(draft.text)),
                    record: Record {
                        id: Some(draft.id),
                        created: Some(draft.begun),
                        changed: Some(written),
                    },
                    ..spot
                })
            });
            Finished {
                changed: added.is_some(),
                added,
            }
        }
    };
    list.stamp(written, new_id);
    finished
}

impl Session {
    /// Readies the highlights for text that comes in place of what there is,
    /// and says whether to look for them in it, and if so, whether also for
    /// those that moved.
    pub(crate) fn before_text(&mut self, change: &Change) -> Option<bool> {
        let looking = self.highlights.request.take();
        match change {
            // What was asked goes with the old text thread.
            Change::LaidOut => Some(looking.is_some_and(|request| request.relocate)),
            Change::Edited(_) => {
                self.quote_at_hand();
                self.highlights.contents_changed();
                self.highlights.searched = None;
                Some(true)
            }
            Change::Other => {
                // Not a new list: no highlight is to get the id of one there
                // was.
                self.highlights.list.replace(Vec::new());
                self.highlights.draft = None;
                self.highlights.searched = None;
                None
            }
        }
    }

    /// Asks the text thread about the highlights: a quote for those without
    /// one, and with `relocate` the places of those that moved. The pages
    /// `unread` could not be read when all were last looked for in this very
    /// text. Takes the place of the request under way, and looks as widely as
    /// that did.
    pub(crate) fn look(&mut self, relocate: bool, unread: Vec<usize>) {
        let highlights = &self.highlights;
        let relocate = relocate || highlights.request.as_ref().is_some_and(|r| r.relocate);
        if highlights.to_find().is_empty() && !(relocate && highlights.list.has_steps()) {
            self.highlights.searched = Some(Searched::NothingToFind);
            self.note_searched();
            return;
        }
        self.quote_at_hand();
        let asked = self.highlights.to_find();
        let steps: Vec<_> = if relocate {
            self.highlights.list.in_steps().cloned().collect()
        } else {
            Vec::new()
        };
        // In text that reflows one with a quote is only looked for after a
        // change. Without one there is nothing to look for, and nothing to
        // ask where none is to be taken either.
        let asks = |h: &Annotation| match h.quote {
            Some(_) => relocate,
            None => !h.old_place,
        };
        if self.locations.reflows() && !asked.iter().chain(&steps).any(asks) {
            return;
        }
        let Some(Reader { thread, .. }) = &self.reader else {
            return;
        };
        if relocate {
            thread.find_again(asked.clone(), steps, unread);
        } else {
            thread.anchor(asked.clone(), true, false);
        }
        self.highlights.request = Some(Request {
            asked,
            relocate,
            answer: None,
        });
    }

    /// Whether highlights are being looked for that may be hidden once the
    /// answer is there. Until then it isn't known which step of Undo and Redo
    /// is the next that the reader can see.
    fn may_hide(&self) -> bool {
        let looking = self.highlights.request.as_ref();
        looking.is_some_and(|request| request.relocate) && !self.is_gone()
    }

    fn new_draft(&self, target: DraftTarget, text: String) -> Draft {
        Draft::new(target, text, new_id(), self.highlights.clock.now())
    }

    fn step(&mut self, back: bool) -> Stepped {
        self.finish_note();
        if self.may_hide() {
            self.highlights.list.hold(back);
            return Stepped::Waits;
        }
        self.step_now(back)
    }

    fn step_now(&mut self, back: bool) -> Stepped {
        let Some(id) = self.highlights.list.next_step(back) else {
            return Stepped::Nothing;
        };
        (self.highlights).change(|list| if back { list.undo() } else { list.redo() });
        // It may bring back one made before that was given a quote.
        self.look(false, Vec::new());
        Stepped::Changed(id)
    }
}

/// Highlights and notes.
///
/// A change that leaves one without a quote, the text it is found by, also
/// asks the text thread for that. The answers come through
/// [`receive`](Self::receive) and are put in by
/// [`apply_found`](Self::apply_found), or both by [`update`](Self::update).
impl Session {
    /// Takes the highlights and notes that were saved for this document, and
    /// has them looked for if its file was edited since. For a session just
    /// made, after [`replace`](Self::replace): only then is there text to look
    /// in. To be called also with none, as [`take_searched`](Self::take_searched)
    /// tells then that there are none to look for.
    pub(crate) fn restore(&mut self, saved: Saved) {
        debug_assert!(self.highlights.draft.is_none(), "its note is replaced");
        debug_assert!(!self.is_looking(), "the answer is for other highlights");
        let Saved {
            annotations,
            edited,
            unread,
            old_places,
        } = saved;
        self.highlights.searched = None;
        self.highlights.list.replace(annotations);
        // Saved by the next timed save: they aren't as they were saved.
        self.highlights.list.give_ids(new_id);
        if old_places {
            self.highlights.contents_changed();
        }
        self.look(edited, unread);
    }

    /// All highlights and notes, but for a note being written: see
    /// [`draft`](Self::draft).
    pub fn annotations(&self) -> &Annotations {
        &self.highlights.list
    }

    /// All highlights and notes in the order of the text, those at the same
    /// place in the order they were made. One whose text is gone is where its
    /// text was. A note being written comes in once it is finished.
    pub fn list(&self) -> Vec<Listed<'_>> {
        let mut all: Vec<_> = (self.highlights.list.iter())
            .map(|(id, annotation)| Listed {
                id,
                annotation,
                page: annotation
                    .pages(self.locations())
                    .next()
                    .filter(|_| !annotation.orphaned),
            })
            .collect();
        all.sort_by_key(|listed| (listed.annotation.span(), listed.id));
        all
    }

    /// Highlights the text between two carets, in either order; `None`
    /// if there is none.
    ///
    /// In text that reflows, have the text of the last page at hand, by
    /// [`want_text`](Self::want_text): without it, spaces that a line is
    /// broken at may be highlighted too. The same goes for
    /// [`resize`](Self::resize).
    pub fn add_highlight(
        &mut self,
        a: Caret,
        b: Caret,
        colour: HighlightColour,
    ) -> Option<AnnotationId> {
        let text = |page| self.texts.get(page);
        let highlight = Annotation::from_carets(a, b, colour, &self.locations, text)?;
        let id = self.highlights.change(|list| list.add(highlight))?;
        self.look(false, Vec::new());
        Some(id)
    }

    /// Puts highlight `id` on the text between two carets. `false`, and no
    /// change, if it is there already or there is no text.
    pub fn resize(&mut self, id: AnnotationId, a: Caret, b: Caret) -> bool {
        let text = |page| self.texts.get(page);
        let locations = &self.locations;
        let resized = (self.highlights).change(|list| list.set_range(id, a, b, locations, text));
        if resized {
            self.look(false, Vec::new());
        }
        resized
    }

    /// `false` if `id` has that colour already.
    pub fn set_colour(&mut self, id: AnnotationId, colour: HighlightColour) -> bool {
        self.highlights.change(|list| list.set_colour(id, colour))
    }

    /// Removes a highlight with its note, or a note at a spot; also the text
    /// being written for it.
    pub fn remove(&mut self, id: AnnotationId) -> bool {
        if self.highlights.draft_on() == Some(id) {
            self.highlights.draft = None;
        }
        self.highlights.change(|list| list.remove(id)).is_some()
    }

    /// Removes the note of `id`, and the text being written for it. A
    /// highlight stays. `false` if it had no note yet; the text being written
    /// is gone then too.
    pub fn remove_note(&mut self, id: AnnotationId) -> bool {
        if self.highlights.draft_on() == Some(id) {
            self.highlights.draft = None;
        }
        self.highlights.change(|list| list.set_note(id, None))
    }

    /// See [`Annotations::set_card`].
    pub fn set_card(
        &mut self,
        id: AnnotationId,
        size: Option<[f32; 2]>,
        offset: Option<[f32; 2]>,
    ) -> bool {
        self.highlights.list.set_card(id, size, offset)
    }

    /// The note being written, which isn't in the document yet.
    pub fn draft(&self) -> Option<&Draft> {
        self.highlights.draft.as_ref()
    }

    /// Begins to write the note of `id`, from the text it has; goes on if that
    /// is being written already. Another being written is finished first.
    /// `false` if there is no such highlight or note.
    pub fn begin_note(&mut self, id: AnnotationId) -> bool {
        if self.highlights.draft_on() == Some(id) {
            return true;
        }
        self.finish_note();
        let Some(annotation) = self.highlights.list.get(id) else {
            return false;
        };
        let text = (annotation.note.as_ref()).map_or_else(String::new, |note| note.text.clone());
        self.highlights.draft = Some(self.new_draft(DraftTarget::Note(id), text));
        true
    }

    /// Begins a new note at a spot in the text. Another being written is
    /// finished first.
    pub fn begin_note_at(&mut self, at: Location) {
        self.highlights.finish();
        self.highlights.draft = Some(self.new_draft(DraftTarget::NewSpot(at), String::new()));
        // Its quote is asked for now: the text can change while it is written.
        self.look(false, Vec::new());
    }

    /// The note being written has this text now. `false`, and the text goes
    /// nowhere, if none is being written: finishing it, Undo, Redo and
    /// beginning another note all end that.
    pub fn write_text(&mut self, text: &str) -> bool {
        let Some(draft) = &mut self.highlights.draft else {
            return false;
        };
        if draft.text != text {
            text.clone_into(&mut draft.text);
            draft.written = self.highlights.clock.now();
        }
        true
    }

    /// The colour that a new note being written gets.
    pub fn set_draft_colour(&mut self, colour: HighlightColour) {
        if let Some(draft) = &mut self.highlights.draft
            && draft.colour != Some(colour)
        {
            draft.colour = Some(colour);
            draft.written = self.highlights.clock.now();
        }
    }

    /// Puts the note being written into the document, as one change to undo.
    /// An empty text removes the note there was, and leaves nothing of a new
    /// one.
    pub fn finish_note(&mut self) -> Finished {
        let finished = self.highlights.finish();
        if finished.added.is_some() {
            self.look(false, Vec::new());
        }
        finished
    }

    /// Drops what is being written.
    pub fn drop_note(&mut self) {
        self.highlights.draft = None;
    }

    /// Whether the note being written is on text that is no longer there.
    pub fn draft_is_hidden(&self) -> bool {
        let Some(draft) = &self.highlights.draft else {
            return false;
        };
        match draft.target {
            DraftTarget::Note(id) => (self.highlights.list.get(id)).is_some_and(|a| a.orphaned),
            DraftTarget::NewSpot(_) => draft.spot().is_some_and(|spot| spot.orphaned),
        }
    }

    /// Undoes the last change that the reader can see. A note being written is
    /// finished first, and is then the last change. So it is no longer being
    /// written, whatever is returned.
    pub fn undo(&mut self) -> Stepped {
        self.step(true)
    }

    /// Does again what was undone last, as [`undo`](Self::undo) undoes it. If
    /// finishing the note being written changed something, there is
    /// [`Nothing`](Stepped::Nothing) left to redo, and that change stays.
    pub fn redo(&mut self) -> Stepped {
        self.step(false)
    }

    /// Whether there is something to undo, as far as is known now. That can
    /// change in any [`update`](Self::update) or
    /// [`apply_found`](Self::apply_found), also when that changes none of the
    /// highlights. The same goes for [`can_redo`](Self::can_redo).
    pub fn can_undo(&self) -> bool {
        // A change of what is hidden is passed over.
        let draft = self.highlights.draft_changes() && !self.draft_is_hidden();
        draft || self.highlights.list.next_step(true).is_some()
    }

    /// Whether there is something to redo, as far as is known now.
    pub fn can_redo(&self) -> bool {
        // The draft is finished first, and after a change there is nothing to
        // redo.
        !self.highlights.draft_changes() && self.highlights.list.next_step(false).is_some()
    }

    /// Carries out the first Undo or Redo that waits, if it can be now.
    /// `None` when none is left; call it until then. All that wait are dropped
    /// if a note is being written: the reader has gone on to that.
    pub fn step_waiting(&mut self) -> Option<Stepped> {
        if self.may_hide() {
            return None;
        }
        if self.highlights.draft.is_some() {
            self.highlights.list.forget_waiting();
        }
        let back = self.highlights.list.release()?;
        Some(self.step_now(back))
    }

    /// Whether the text thread was asked about the highlights, and its answer
    /// is not put in yet.
    pub fn is_looking(&self) -> bool {
        self.highlights.request.is_some()
    }

    /// Whether [`apply_found`](Self::apply_found) has an answer to put in.
    pub fn has_found(&self) -> bool {
        let request = self.highlights.request.as_ref();
        request.is_some_and(|request| request.answer.is_some())
    }

    /// Puts in what the text thread has found. If the highlights have changed
    /// since it was asked, it is asked again instead.
    pub fn apply_found(&mut self) -> Found {
        let request = &mut self.highlights.request;
        let Some(Request {
            asked,
            relocate,
            answer: Some(answer),
        }) = request.take_if(|request| request.answer.is_some())
        else {
            return Found::default();
        };
        if asked != self.highlights.to_find() {
            // Changed in a way that asked nothing, as a colour or a removal.
            self.look(relocate, Vec::new());
            return Found::default();
        }
        let Anchored {
            mut items,
            relocated,
            unread,
            unsettled,
            mut steps,
        } = answer;
        let changed = items != asked;
        self.highlights.with_new_spot(|spot| {
            if let Some(found) = items.pop() {
                // A step of Undo at the same place was not looked for apart.
                steps.push((spot.clone(), found.clone()));
                *spot = found;
            }
        });
        self.highlights.list.anchored(items, &steps);
        // With some still to be looked for the document counts as edited, for
        // each opening until they are found.
        if relocate && !unsettled {
            self.highlights.searched = Some(Searched::Read { unread });
            self.note_searched();
        }
        Found { changed, relocated }
    }

    /// How far the text was searched for the highlights, once for each time
    /// that is new, to save it with them.
    ///
    /// It says what [`Saved`] is to have the next time. After an edit that is
    /// `edited`, until this gives something: with
    /// [`NothingToFind`](Searched::NothingToFind) no longer, and with
    /// [`Read`](Searched::Read) only if there are `unread` pages, which are
    /// saved too.
    pub(crate) fn take_searched(&mut self) -> Option<Searched> {
        self.highlights.searched.take()
    }

    /// Gives the highlights without a quote one from the pages' text, where it
    /// is at hand. For before they are saved, if the text thread may not get
    /// to them in time.
    pub(crate) fn quote_at_hand(&mut self) {
        let pages = AtHand {
            texts: &self.texts,
            locations: &self.locations,
        };
        let quote =
            |highlight: &Annotation| noido_core::read_quote(highlight, &pages).ok().flatten();
        self.highlights.list.fill_quotes(quote);
        self.highlights.with_new_spot(|spot| {
            if spot.quote.is_none() && !spot.old_place {
                spot.quote = quote(spot);
            }
        });
    }

    /// The highlights and notes with the one being written among them, so that
    /// quitting doesn't lose it. Call [`quote_at_hand`](Self::quote_at_hand)
    /// first.
    pub(crate) fn to_save(&self) -> Vec<Annotation> {
        let Some(draft) = &self.highlights.draft else {
            return self.annotations().items().to_vec();
        };
        // The steps of Undo aren't copied for a save.
        let mut list = self.annotations().without_steps();
        finish(draft.clone(), &mut list);
        list.items().to_vec()
    }

    /// Takes in all that has come: [`receive`](Self::receive),
    /// [`apply_found`](Self::apply_found), and
    /// [`step_waiting`](Self::step_waiting) until none is left. Then it saves
    /// what is due: see [`save_settled`](Self::save_settled), also for `now`.
    ///
    /// Call it after a wake, when [`Updated::save_in`] is over, and after each
    /// change: the time until a save counts from the call that first sees the
    /// change.
    ///
    /// A note being written whose text is gone stays, as the reader may still
    /// be typing: see [`draft_is_hidden`](Self::draft_is_hidden).
    pub fn update(&mut self, now: f64) -> Updated {
        let received = self.receive();
        let found = self.apply_found();
        let mut stepped = Vec::new();
        while let Some(step) = self.step_waiting() {
            if let Stepped::Changed(id) = step {
                stepped.push(id);
            }
        }
        Updated {
            received,
            found,
            stepped,
            save_in: self.save_settled(now),
        }
    }
}

/// For the tests of the apps.
#[cfg(any(test, feature = "test-util"))]
impl Session {
    /// To change the list without anything being asked of the text thread.
    pub fn annotations_mut(&mut self) -> &mut Annotations {
        &mut self.highlights.list
    }

    /// Has the dates of changes come from `clock` from now on.
    pub fn set_clock(&mut self, clock: impl Fn() -> Seconds + Send + 'static) {
        self.highlights.clock = Clock(Box::new(clock));
    }

    /// Asks the text thread about the highlights, and has those that moved
    /// searched for with `relocate`.
    pub fn look_again(&mut self, relocate: bool) {
        self.look(relocate, Vec::new());
    }

    /// Whether Undo and Redo would wait now.
    pub fn undo_waits(&self) -> bool {
        self.may_hide()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use noido_core::{DocPoint, PageTextState};
    use noido_engine::Rect;
    use noido_state::{DocKey, Store};
    use noido_text::{PageText, testing};

    use super::*;
    use crate::testing::{
        Closed, HANG, Kept, Lines, Open, an_edit, reading, session, source, until,
    };
    use crate::{Mark, Resume};
    use HighlightColour::{Blue, Green, Yellow};

    /// Where `word` is on the pages.
    fn carets(s: &Open, word: &str) -> (Caret, Caret) {
        let pages = s.lines.pages.iter().map(|lines| lines.join("\n"));
        let mut found = pages.enumerate().filter_map(|(page, text)| {
            let start = text[..text.find(word)?].chars().count();
            let at = |char| Caret { page, char };
            Some((at(start), at(start + word.chars().count())))
        });
        found.next().expect("the word is there")
    }

    fn mark(s: &mut Open, word: &str) -> AnnotationId {
        let (a, b) = carets(s, word);
        s.add_highlight(a, b, Yellow).expect("it is on text")
    }

    fn place(s: &Open, word: &str) -> Location {
        let start = carets(s, word).0;
        (s.locations().location(start.page, start.char)).expect("it is in the text")
    }

    /// The words that `id` is on; `None` if its text is gone.
    fn words(s: &Open, id: AnnotationId) -> Option<String> {
        let highlight = s.annotations().get(id).expect("it is in the list");
        if highlight.orphaned {
            return None;
        }
        let (a, b) = highlight.carets(s.locations()).expect("it is on a page");
        let on = |page: usize| {
            let text = s.lines.pages[page].join("\n");
            let count = text.chars().count();
            let from = if page == a.page { a.char } else { 0 };
            let to = if page == b.page { b.char } else { count };
            text.chars().take(to).skip(from).collect::<String>()
        };
        let words = (a.page..=b.page).map(on).collect::<Vec<_>>().join("\n");
        // One that ends with its page ends where the next one starts.
        Some(words.trim_end().to_owned())
    }

    fn colour(s: &Open, id: AnnotationId) -> Option<HighlightColour> {
        s.annotations().get(id).unwrap().colour
    }

    fn note(s: &Open, id: AnnotationId) -> Option<&str> {
        let note = s.annotations().get(id)?.note.as_ref()?;
        Some(note.text.as_str())
    }

    fn notes(s: &Open) -> Vec<&str> {
        let notes = s.annotations().notes();
        notes
            .filter_map(|(_, a)| Some(a.note.as_ref()?.text.as_str()))
            .collect()
    }

    /// Puts in answers until nothing more is asked, and returns all that they
    /// changed.
    fn settle(s: &mut Open) -> Found {
        let mut all = Found::default();
        while s.is_looking() {
            until(s, Session::has_found);
            let found = s.apply_found();
            all.changed |= found.changed;
            all.relocated |= found.relocated;
        }
        all
    }

    fn page_text(text: &str) -> Arc<PageText> {
        let lines: Vec<_> = text.lines().collect();
        Arc::new(PageText::new(testing::page(&lines)))
    }

    /// Changes the text to that of `engine`, which isn't read before
    /// [`Lines::hold`] lets it.
    fn edit_held(s: &mut Open, pages: &[&str]) -> Lines {
        let engine = Lines::new(pages);
        engine.hold(true);
        s.change_to(&engine, an_edit());
        engine
    }

    #[test]
    fn highlights_hits_and_undo_stay_when_memory_is_released() {
        let mut s = session(&["a cat sat", "a dog sat"]);
        let id = mark(&mut s, "cat");
        settle(&mut s);
        s.set_colour(id, Green);
        s.edit_query("sat", 0.0);
        s.start_search(0, crate::First::Jump);
        until(&mut s, |s| s.search().hits().len() == 2);
        s.count();
        until(&mut s, |s| s.counts().is_some());
        s.release_memory(|_| false);
        s.receive();
        assert_eq!(words(&s, id).unwrap(), "cat");
        assert_eq!(s.search().hits().len(), 2);
        assert!(s.counts().is_some());
        assert!(matches!(s.undo(), Stepped::Changed(_)));
        assert_eq!(s.annotations().get(id).unwrap().colour, Some(Yellow));

        // While they are looked for too.
        let engine = edit_held(&mut s, &["a new page", "a cat sat", "a dog sat"]);
        s.release_memory(|_| false);
        assert!(s.is_looking());
        engine.hold(false);
        settle(&mut s);
        assert_eq!(words(&s, id).unwrap(), "cat");
        assert!(matches!(s.redo(), Stepped::Changed(_)));
        assert_eq!(s.annotations().get(id).unwrap().colour, Some(Green));
    }

    #[test]
    fn a_new_highlight_gets_its_quote_without_being_asked_for() {
        let mut s = session(&["a cat sat"]);
        let id = mark(&mut s, "cat");
        assert!(s.is_looking());
        settle(&mut s);
        let quote = s.annotations().get(id).unwrap().quote.clone();
        assert_eq!(quote.unwrap().exact, "cat");
    }

    #[test]
    fn a_resized_highlight_gets_another_quote() {
        let mut s = session(&["a cat sat"]);
        let id = mark(&mut s, "cat");
        settle(&mut s);
        let (a, b) = carets(&s, "cat sat");
        assert!(s.resize(id, b, a));
        assert!(!s.resize(id, a, b), "it is there already");
        settle(&mut s);
        let quote = s.annotations().get(id).unwrap().quote.clone();
        assert_eq!(quote.unwrap().exact, "cat sat");
    }

    #[test]
    fn nothing_between_two_carets_is_no_highlight() {
        let mut s = session(&["a cat"]);
        let (a, _) = carets(&s, "cat");
        assert_eq!(s.add_highlight(a, a, Yellow), None);
        assert!(s.annotations().items().is_empty());
        assert!(!s.is_looking());
    }

    #[test]
    fn a_highlight_follows_its_text_into_an_edited_file() {
        let mut s = session(&["a cat sat"]);
        let id = mark(&mut s, "cat");
        settle(&mut s);
        s.change_to(&Lines::new(&["a new page", "then a cat sat"]), an_edit());
        let found = settle(&mut s);
        assert_eq!(words(&s, id).unwrap(), "cat");
        assert!(found.changed && found.relocated);
    }

    /// The file is edited before the text thread got to the new highlight and
    /// the new note, but the app has the page.
    #[test]
    fn what_was_just_made_follows_its_text_too() {
        let engine = Lines::new(&["a cat sat"]);
        engine.hold(true);
        let mut s = reading(&engine);
        let id = mark(&mut s, "cat");
        let sat = place(&s, "sat");
        s.begin_note_at(sat);
        s.put_text(0, page_text("a cat sat"));
        s.change_to(&Lines::new(&["a new page", "then a cat sat"]), an_edit());
        engine.hold(false);
        settle(&mut s);
        assert_eq!(words(&s, id).unwrap(), "cat");
        let sat = place(&s, "sat");
        assert_eq!(s.draft().unwrap().target, DraftTarget::NewSpot(sat));
    }

    #[test]
    fn a_highlight_without_a_quote_takes_none_from_other_text() {
        let engine = Lines::new(&["a cat sat"]);
        engine.hold(true);
        let mut s = reading(&engine);
        let id = mark(&mut s, "cat");
        s.change_to(&Lines::new(&["a dog sat"]), an_edit());
        engine.hold(false);
        settle(&mut s);
        assert_eq!(s.annotations().get(id).unwrap().quote, None);
    }

    #[test]
    fn a_highlight_whose_text_is_gone_is_kept_and_found_when_the_text_is_back() {
        let mut s = session(&["a cat sat"]);
        let id = mark(&mut s, "cat");
        settle(&mut s);
        s.change_to(&Lines::new(&["a dog ran"]), an_edit());
        assert!(settle(&mut s).relocated);
        assert_eq!(words(&s, id), None);
        s.change_to(&Lines::new(&["here", "a cat sat"]), an_edit());
        assert!(settle(&mut s).relocated);
        assert_eq!(words(&s, id).unwrap(), "cat");
    }

    const STORY: [&str; 4] = ["a cat sat", "on a mat", "by the door", "all day"];

    #[test]
    fn a_new_layout_goes_on_looking_for_moved_highlights() {
        let mut s = reading(&Lines::flowing(&STORY, 2));
        let id = mark(&mut s, "door");
        settle(&mut s);
        let edited = [
            "once more",
            "a cat sat",
            "on a mat",
            "by the door",
            "all day",
        ];
        let held = Lines::flowing(&edited, 2);
        held.hold(true);
        s.change_to(&held, an_edit());
        s.change_to(&Lines::flowing(&edited, 1), Change::LaidOut);
        held.hold(false);
        settle(&mut s);
        assert_eq!(words(&s, id).unwrap(), "door");
        assert_eq!(s.take_searched(), Some(Searched::Read { unread: vec![] }));
    }

    #[test]
    fn a_new_layout_goes_on_asking_for_a_quote() {
        let held = Lines::flowing(&STORY, 2);
        held.hold(true);
        let mut s = reading(&held);
        mark(&mut s, "door");
        s.change_to(&Lines::flowing(&STORY, 1), Change::LaidOut);
        held.hold(false);
        assert!(settle(&mut s).changed);
        assert_eq!(s.take_searched(), None, "no more than was asked for");
    }

    #[test]
    fn a_new_layout_changes_nothing_by_itself() {
        let mut s = reading(&Lines::flowing(&STORY, 2));
        let id = mark(&mut s, "door");
        settle(&mut s);
        s.set_colour(id, Green);
        s.begin_note(id);
        s.write_text("half");
        s.change_to(&Lines::flowing(&STORY, 1), Change::LaidOut);
        assert!(!s.is_looking(), "there is nothing to ask");
        assert_eq!(words(&s, id).unwrap(), "door");
        assert_eq!(s.draft().unwrap().text, "half");
        assert_eq!(s.undo(), Stepped::Changed(id));
        assert_eq!(s.undo(), Stepped::Changed(id));
        assert_eq!(colour(&s, id), Some(Yellow));
    }

    #[test]
    fn another_document_has_none_of_the_highlights_or_steps_of_the_old_one() {
        let mut s = session(&["a cat sat"]);
        let id = mark(&mut s, "cat");
        let spot = place(&s, "sat");
        s.begin_note_at(spot);
        s.write_text("half");
        s.change_to(&Lines::new(&["a cat sat"]), Change::Other);
        assert!(s.annotations().items().is_empty());
        assert_eq!(s.draft(), None);
        assert!(!s.is_looking());
        assert!(!s.can_undo());
        assert_eq!(s.undo(), Stepped::Nothing);
        assert_ne!(mark(&mut s, "cat"), id);
    }

    #[test]
    fn a_change_after_an_answer_came_keeps_the_answer_out() {
        let mut s = session(&["a cat sat"]);
        let id = mark(&mut s, "cat");
        settle(&mut s);
        s.change_to(&Lines::new(&["a new page", "then a cat sat"]), an_edit());
        until(&mut s, Session::has_found);
        s.set_colour(id, Green);
        assert_eq!(s.apply_found(), Found::default());
        assert_eq!(s.take_searched(), None);
        assert!(s.is_looking() && !s.has_found());
        // Still in the whole document.
        assert!(settle(&mut s).relocated);
        assert_eq!(words(&s, id).unwrap(), "cat");
        assert_eq!(colour(&s, id), Some(Green));
    }

    /// Its list is shorter than the one there is now.
    #[test]
    fn an_answer_to_an_earlier_request_is_dropped() {
        let engine = Lines::new(&["a cat sat"]);
        let mut s = reading(&engine);
        mark(&mut s, "cat");
        s.wakes.recv_timeout(HANG).expect("not woken");
        // The next answer has to wait for the page.
        s.forget_on_thread(0);
        engine.hold(true);
        let sat = mark(&mut s, "sat");
        s.receive();
        assert!(s.is_looking() && !s.has_found());
        engine.hold(false);
        settle(&mut s);
        let quote = s.annotations().get(sat).unwrap().quote.clone();
        assert_eq!(quote.unwrap().exact, "sat");
    }

    /// The first answer came, and isn't put in, when more is asked.
    #[test]
    fn a_new_request_looks_as_widely_as_the_one_it_replaces() {
        let mut s = session(&["a cat sat"]);
        let id = mark(&mut s, "cat");
        settle(&mut s);
        s.change_to(&Lines::new(&["a new page", "then a cat sat"]), an_edit());
        until(&mut s, Session::has_found);
        let other = mark(&mut s, "new");
        assert!(!s.has_found());
        settle(&mut s);
        assert_eq!(words(&s, id).unwrap(), "cat");
        assert_eq!(words(&s, other).unwrap(), "new");
    }

    #[test]
    fn a_note_being_written_follows_its_text_when_the_file_is_edited() {
        let mut s = session(&["a cat sat"]);
        let spot = place(&s, "cat");
        s.begin_note_at(spot);
        s.write_text("half a");
        settle(&mut s);
        s.change_to(&Lines::new(&["a new page", "then a cat sat"]), an_edit());
        s.write_text("half a note");
        settle(&mut s);
        assert!(!s.draft_is_hidden());
        let id = s.finish_note().added.unwrap();
        let there = s.annotations().get(id).unwrap().span().0;
        assert_eq!(there, place(&s, "cat"));
        assert_eq!(note(&s, id), Some("half a note"));
    }

    #[test]
    fn a_note_being_written_is_kept_when_its_text_goes() {
        let mut s = session(&["a cat sat"]);
        let spot = place(&s, "cat");
        s.begin_note_at(spot);
        s.write_text("half");
        settle(&mut s);
        s.change_to(&Lines::new(&["something else"]), an_edit());
        settle(&mut s);
        assert!(s.draft_is_hidden());
        let id = s.finish_note().added.unwrap();
        assert!(s.annotations().get(id).unwrap().orphaned);

        // And one on a highlight.
        let id = mark(&mut s, "else");
        settle(&mut s);
        s.begin_note(id);
        assert!(!s.draft_is_hidden());
        s.change_to(&Lines::new(&["a third text"]), an_edit());
        settle(&mut s);
        assert!(s.draft_is_hidden());
    }

    /// The new spot was not given a quote before the text was another.
    #[test]
    fn a_note_begun_just_before_an_edit_takes_no_quote_from_the_new_text() {
        let engine = Lines::new(&["a cat sat"]);
        engine.hold(true);
        let mut s = reading(&engine);
        let spot = place(&s, "cat");
        s.begin_note_at(spot);
        s.change_to(&Lines::new(&["a dog ran"]), an_edit());
        engine.hold(false);
        settle(&mut s);
        s.put_text(0, page_text("a dog ran"));
        s.quote_at_hand();
        s.write_text("x");
        let id = s.finish_note().added.unwrap();
        settle(&mut s);
        assert_eq!(s.annotations().get(id).unwrap().quote, None);
    }

    #[test]
    fn a_note_being_written_is_saved_but_is_no_step_of_undo() {
        let mut s = session(&["a cat sat"]);
        let spot = place(&s, "cat");
        s.begin_note_at(spot);
        s.set_draft_colour(Blue);
        s.write_text("half");
        let saved = s.to_save();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].note.as_ref().unwrap().text, "half");
        assert_eq!(saved[0].colour, Some(Blue));
        assert!(s.annotations().items().is_empty());
        assert!(!s.annotations().has_steps());
        assert_eq!(s.draft().unwrap().text, "half");
        s.drop_note();
        assert!(s.to_save().is_empty());

        let id = mark(&mut s, "sat");
        s.begin_note(id);
        s.write_text("on it");
        assert_eq!(s.to_save()[0].note.as_ref().unwrap().text, "on it");
        assert_eq!(note(&s, id), None);
    }

    #[test]
    fn a_finished_note_is_one_step_of_undo() {
        let mut s = session(&["a cat sat"]);
        let spot = place(&s, "cat");
        s.begin_note_at(spot);
        s.set_draft_colour(Blue);
        s.write_text("on");
        s.write_text("one");
        let finished = s.finish_note();
        let id = finished.added.unwrap();
        assert!(finished.changed);
        assert_eq!((note(&s, id), colour(&s, id)), (Some("one"), Some(Blue)));
        assert_eq!(s.finish_note(), Finished::default());

        s.begin_note(id);
        assert_eq!(s.draft().unwrap().text, "one");
        assert_eq!(s.finish_note(), Finished::default(), "the same text");
        s.begin_note(id);
        s.write_text("two");
        let only_changed = Finished {
            changed: true,
            added: None,
        };
        assert_eq!(s.finish_note(), only_changed);
        assert_eq!(s.undo(), Stepped::Changed(id));
        assert_eq!(note(&s, id), Some("one"));
        assert_eq!(s.undo(), Stepped::Changed(id));
        assert!(s.annotations().items().is_empty());
        assert_eq!(s.undo(), Stepped::Nothing);
        assert_eq!(s.redo(), Stepped::Changed(id));
        assert_eq!(notes(&s), ["one"]);
    }

    /// The first answer after it is about the finished note.
    #[test]
    fn a_finished_note_is_asked_about_at_once() {
        let engine = Lines::new(&["a cat sat"]);
        engine.hold(true);
        let mut s = reading(&engine);
        let cat = place(&s, "cat");
        s.begin_note_at(cat);
        s.write_text("one");
        s.finish_note();
        engine.hold(false);
        until(&mut s, Session::has_found);
        assert!(s.apply_found().changed);
        assert!(s.annotations().items()[0].quote.is_some());
    }

    /// Such an app would lose what is typed from then on.
    #[test]
    fn an_app_that_writes_on_after_undo_or_redo_is_told() {
        for back in [true, false] {
            let mut s = session(&["a cat sat"]);
            let sat = place(&s, "sat");
            s.begin_note_at(sat);
            assert!(s.write_text("one"));
            if back {
                s.undo()
            } else {
                s.redo()
            };
            assert!(!s.write_text("one more"));
            assert_eq!(notes(&s), if back { vec![] } else { vec!["one"] });
        }
    }

    #[test]
    fn beginning_a_note_finishes_the_one_before() {
        let mut s = session(&["a cat sat"]);
        let id = mark(&mut s, "a");
        let (cat, sat) = (place(&s, "cat"), place(&s, "sat"));
        s.begin_note_at(cat);
        s.write_text("one");
        s.begin_note_at(sat);
        assert_eq!(notes(&s), ["one"]);
        assert_eq!(s.draft().unwrap().target, DraftTarget::NewSpot(sat));
        s.write_text("two");
        assert!(s.begin_note(id));
        assert_eq!(notes(&s), ["one", "two"]);
        assert_eq!(s.draft().unwrap().text, "");
        s.write_text("three");
        assert!(s.begin_note(id), "it goes on");
        assert_eq!(s.draft().unwrap().text, "three");
        // Both new ones and the one being written get a quote.
        settle(&mut s);
        assert!(s.annotations().items().iter().all(|a| a.quote.is_some()));

        s.remove(id);
        assert!(!s.begin_note(id));
        assert_eq!(s.draft(), None);
    }

    #[test]
    fn an_emptied_note_is_removed_and_an_empty_new_one_leaves_nothing() {
        let mut s = session(&["a cat sat"]);
        let cat = place(&s, "cat");
        s.begin_note_at(cat);
        assert_eq!(s.finish_note(), Finished::default());
        assert!(s.annotations().items().is_empty());
        assert!(!s.can_undo());

        s.begin_note_at(cat);
        s.write_text("one");
        let id = s.finish_note().added.unwrap();
        s.begin_note(id);
        s.write_text("");
        assert!(s.finish_note().changed);
        assert!(!s.annotations().has(id));
        assert_eq!(s.undo(), Stepped::Changed(id));
        assert_eq!(note(&s, id), Some("one"));
    }

    #[test]
    fn what_is_written_for_a_removed_note_goes_with_it() {
        let mut s = session(&["a cat sat"]);
        let (id, other) = (mark(&mut s, "cat"), mark(&mut s, "sat"));
        s.begin_note(id);
        s.write_text("one");
        assert!(s.remove(other));
        assert!(s.draft().is_some());
        assert!(s.remove(id));
        assert_eq!(s.draft(), None);
        assert!(!s.remove(id));

        s.undo();
        s.begin_note(id);
        s.write_text("two");
        s.finish_note();
        s.begin_note(id);
        s.write_text("three");
        assert!(s.remove_note(id));
        assert_eq!(s.draft(), None);
        assert_eq!(note(&s, id), None);
        assert!(s.annotations().has(id), "the highlight stays");
        assert!(!s.remove_note(id));
    }

    #[test]
    fn undo_waits_while_moved_highlights_are_looked_for() {
        // Longer than the neighbours that a quote keeps.
        let line = "a cat sat on the mat by the door all day long";
        let mut s = session(&[line, "a dog ran"]);
        let cat = mark(&mut s, "cat");
        let dog = mark(&mut s, "dog ran");
        s.set_colour(cat, Green);
        s.set_colour(dog, Green);
        settle(&mut s);
        let engine = edit_held(&mut s, &[&format!("here {line}")]);
        assert_eq!(s.undo(), Stepped::Waits);
        assert_eq!(s.step_waiting(), None);
        assert_eq!(colour(&s, dog), Some(Green));
        engine.hold(false);
        until(&mut s, Session::has_found);
        assert_eq!(s.step_waiting(), None, "not put in yet");
        settle(&mut s);
        // The last change is one that the reader can't see any more.
        assert_eq!(s.step_waiting(), Some(Stepped::Changed(cat)));
        assert_eq!(s.step_waiting(), None);
        assert_eq!(colour(&s, cat), Some(Yellow));
        assert_eq!(colour(&s, dog), Some(Green));
    }

    #[test]
    fn undo_does_not_wait_for_a_quote() {
        let engine = Lines::new(&["a cat sat"]);
        engine.hold(true);
        let mut s = reading(&engine);
        let id = mark(&mut s, "cat");
        assert!(s.is_looking());
        assert_eq!(s.undo(), Stepped::Changed(id));
        engine.hold(false);
    }

    /// It was removed before it had a quote.
    #[test]
    fn a_highlight_that_undo_brings_back_gets_its_quote() {
        let mut s = session(&["a cat sat"]);
        let id = mark(&mut s, "cat");
        s.remove(id);
        settle(&mut s);
        s.undo();
        settle(&mut s);
        assert!(s.annotations().get(id).unwrap().quote.is_some());
    }

    #[test]
    fn a_note_begun_after_a_waiting_undo_drops_it() {
        let mut s = session(&["a cat sat"]);
        let id = mark(&mut s, "cat");
        s.set_colour(id, Green);
        settle(&mut s);
        let engine = edit_held(&mut s, &["here a cat sat"]);
        assert_eq!(s.undo(), Stepped::Waits);
        let sat = place(&s, "sat");
        s.begin_note_at(sat);
        engine.hold(false);
        settle(&mut s);
        assert_eq!(s.step_waiting(), None);
        s.drop_note();
        assert_eq!(s.step_waiting(), None);
        assert_eq!(colour(&s, id), Some(Green));
    }

    #[test]
    fn undo_does_not_wait_for_a_text_thread_that_is_gone() {
        let mut s = session(&["a cat sat"]);
        let id = mark(&mut s, "cat");
        settle(&mut s);
        let transforms = s.transforms.clone();
        let closed = crate::Source {
            engine: Arc::new(Closed),
            ..source(&s.lines, &transforms)
        };
        s.replace(closed, an_edit());
        until(&mut s, Session::is_gone);
        assert_eq!(s.undo(), Stepped::Changed(id));
    }

    #[test]
    fn pages_that_can_not_be_read_are_reported_once() {
        let mut s = session(&["a cat sat", "x"]);
        mark(&mut s, "cat");
        settle(&mut s);
        assert_eq!(s.take_searched(), None, "only a quote was asked for");
        let mut broken = Lines::new(&["a dog ran", "y"]);
        broken.unreadable = Some(1);
        s.change_to(&broken, an_edit());
        assert_eq!(s.take_searched(), None);
        settle(&mut s);
        let read = Searched::Read { unread: vec![1] };
        assert_eq!(s.take_searched(), Some(read));
        assert_eq!(s.take_searched(), None);
    }

    /// They are searched only if one of them can be read now.
    #[test]
    fn pages_that_can_still_not_be_read_are_not_searched_again() {
        let mut before = session(&["a cat sat"]);
        mark(&mut before, "cat");
        settle(&mut before);
        let reads = |unread| {
            let mut broken = Lines::new(&["a dog ran", "x", "y", "z", "and so on"]);
            broken.unreadable = Some(1);
            let mut s = reading(&broken);
            s.restore(Saved {
                annotations: before.to_save(),
                edited: true,
                unread,
                ..Saved::default()
            });
            settle(&mut s);
            broken.reads.load(Ordering::SeqCst)
        };
        assert!(reads(vec![1]) < reads(vec![]));
    }

    #[test]
    fn a_text_that_is_searched_no_more_says_nothing_of_the_next() {
        let mut s = session(&["a cat sat"]);
        mark(&mut s, "cat");
        s.change_to(&Lines::new(&["a dog ran"]), an_edit());
        settle(&mut s);
        s.change_to(&Lines::new(&["a cow ran"]), an_edit());
        assert_eq!(s.take_searched(), None);
        settle(&mut s);
        s.change_to(&Lines::new(&["a pig ran"]), Change::Other);
        assert_eq!(s.take_searched(), None);
    }

    /// The two are looked for as one.
    #[test]
    fn a_removed_note_comes_back_on_its_words_with_a_new_one_begun_there() {
        let mut s = session(&["a cat sat"]);
        let at = Location { part: 0, char: 2 };
        s.begin_note_at(at);
        s.write_text("old");
        s.finish_note();
        settle(&mut s);
        let old = s.annotations().ids()[0];
        s.remove(old);
        s.begin_note_at(at);
        settle(&mut s);
        s.change_to(&Lines::new(&["a cow", "a cat sat"]), an_edit());
        settle(&mut s);
        s.drop_note();
        assert_eq!(s.undo(), Stepped::Changed(old));
        assert_eq!(s.list()[0].page, Some(1));
    }

    /// In text that flows, where pages have no numbers to come back to.
    #[test]
    fn highlights_still_to_be_looked_for_are_not_told_as_searched() {
        let mut s = reading(&Lines::flowing(&STORY, 1));
        mark(&mut s, "door");
        settle(&mut s);
        let mut broken = Lines::flowing(&["a dog ran", "over the hill", "all night"], 1);
        broken.unreadable = Some(1);
        s.change_to(&broken, an_edit());
        settle(&mut s);
        assert_eq!(s.take_searched(), None);
    }

    #[test]
    fn a_document_without_highlights_has_nothing_to_find() {
        let mut s = session(&["a cat sat"]);
        s.restore(Saved {
            edited: true,
            ..Saved::default()
        });
        assert!(!s.is_looking());
        assert_eq!(s.take_searched(), Some(Searched::NothingToFind));
        assert_eq!(s.take_searched(), None);
    }

    /// What Undo may bring back is looked for though the list is empty.
    #[test]
    fn a_removed_highlight_comes_back_where_its_text_is() {
        let mut s = session(&["a cat sat"]);
        let id = mark(&mut s, "cat");
        settle(&mut s);
        s.remove(id);
        s.change_to(&Lines::new(&["a new page", "then a cat sat"]), an_edit());
        assert!(s.is_looking());
        settle(&mut s);
        assert_eq!(s.undo(), Stepped::Changed(id));
        assert_eq!(words(&s, id).unwrap(), "cat");
    }

    #[test]
    fn a_restored_document_that_was_edited_is_looked_through() {
        let mut before = session(&["a cat sat"]);
        mark(&mut before, "cat");
        settle(&mut before);
        let saved = |edited| Saved {
            annotations: before.to_save(),
            edited,
            ..Saved::default()
        };
        let mut s = session(&["a new page", "then a cat sat"]);
        // There were none before, which says nothing of these.
        s.restore(Saved::default());
        s.restore(saved(true));
        assert_eq!(s.take_searched(), None);
        settle(&mut s);
        let id = s.annotations().ids()[0];
        assert_eq!(words(&s, id).unwrap(), "cat");
        assert!(!s.can_undo());
        assert_eq!(s.take_searched(), Some(Searched::Read { unread: vec![] }));

        let engine = Lines::new(&["a cat sat"]);
        let mut same = reading(&engine);
        same.restore(saved(false));
        settle(&mut same);
        assert_eq!(same.take_searched(), None);
    }

    #[test]
    fn a_restored_highlight_from_other_text_takes_no_quote() {
        let mut before = session(&["a cat sat"]);
        mark(&mut before, "cat");
        let saved = Saved {
            annotations: before.to_save(),
            old_places: true,
            ..Saved::default()
        };
        assert_eq!(saved.annotations[0].quote, None);
        let mut s = session(&["a dog ran"]);
        s.restore(saved);
        settle(&mut s);
        assert_eq!(s.annotations().items()[0].quote, None);
    }

    #[test]
    fn a_quote_that_comes_later_is_a_change_but_not_a_move() {
        let mut s = session(&["a cat sat"]);
        mark(&mut s, "cat");
        let only_quoted = Found {
            changed: true,
            relocated: false,
        };
        assert_eq!(settle(&mut s), only_quoted);
        s.look_again(true);
        assert_eq!(settle(&mut s), Found::default());
    }

    #[test]
    fn undo_and_redo_are_offered_only_when_they_would_do_something() {
        let mut s = session(&["a cat sat"]);
        let offered = |s: &Open| (s.can_undo(), s.can_redo());
        assert_eq!(offered(&s), (false, false));
        let id = mark(&mut s, "cat");
        assert_eq!(offered(&s), (true, false));
        s.undo();
        assert_eq!(offered(&s), (false, true));

        // A new note counts once there is something in it.
        let sat = place(&s, "sat");
        s.begin_note_at(sat);
        assert_eq!(offered(&s), (false, true));
        s.write_text("x");
        assert_eq!(offered(&s), (true, false));
        s.write_text("");
        assert_eq!(s.redo(), Stepped::Changed(id));
        s.undo();
        s.redo();
        assert_eq!(s.draft(), None);

        // And one on a highlight if it is another than it was.
        s.undo();
        s.redo();
        s.begin_note(id);
        s.write_text("y");
        s.finish_note();
        s.undo();
        s.begin_note(id);
        assert_eq!(offered(&s), (true, true));
        s.write_text("z");
        assert_eq!(offered(&s), (true, false));
        s.drop_note();
        settle(&mut s);

        // Nothing that the reader can see is left to undo.
        s.begin_note(id);
        s.write_text("z");
        s.change_to(&Lines::new(&["something else"]), an_edit());
        settle(&mut s);
        assert_eq!(offered(&s), (false, false));
        assert_eq!(s.undo(), Stepped::Nothing);
        assert_eq!(note(&s, id), Some("z"));
    }

    #[test]
    fn update_puts_in_what_was_found_and_steps_back() {
        let mut s = session(&["a cat sat"]);
        let id = mark(&mut s, "cat");
        s.set_colour(id, Green);
        s.set_colour(id, Blue);
        settle(&mut s);
        let engine = edit_held(&mut s, &["a new page", "then a cat sat"]);
        s.undo();
        s.undo();
        s.want_text(0);
        assert_eq!(s.update(0.0), Updated::default());
        engine.hold(false);
        let mut all = Updated::default();
        while all.stepped.is_empty() || all.received.pages.is_empty() {
            s.wakes.recv_timeout(HANG).expect("not woken");
            let new = s.update(0.0);
            all.received.pages.extend(new.received.pages);
            all.found.relocated |= new.found.relocated;
            all.stepped.extend(new.stepped);
        }
        assert_eq!(all.stepped, [id, id]);
        assert!(all.found.relocated);
        assert_eq!(all.received.pages, [0]);
        assert_eq!(colour(&s, id), Some(Yellow));
        assert_eq!(words(&s, id).unwrap(), "cat");
    }

    #[test]
    fn a_card_keeps_its_size_and_place_without_a_step() {
        let mut s = session(&["a cat sat"]);
        let id = mark(&mut s, "cat");
        assert!(!s.set_card(id, Some([1.0, 2.0]), None), "it has no note");
        s.begin_note(id);
        s.write_text("x");
        s.finish_note();
        assert!(s.set_card(id, Some([1.0, 2.0]), None));
        let size = s.annotations().get(id).unwrap().note.as_ref().unwrap().size;
        assert_eq!(size, Some([1.0, 2.0]));
        s.undo();
        assert_eq!(note(&s, id), None);
    }

    #[test]
    fn the_list_is_in_the_order_of_the_text() {
        let mut s = session(&["a cat sat", "on the mat"]);
        let mat = mark(&mut s, "mat");
        let sat = mark(&mut s, "sat");
        let cat = mark(&mut s, "cat");
        let at = place(&s, "sat");
        s.begin_note_at(at);
        s.write_text("where it sat");
        let listed = |s: &Open| -> Vec<_> { s.list().iter().map(|l| (l.id, l.page)).collect() };
        let marked = [(cat, Some(0)), (sat, Some(0)), (mat, Some(1))];
        assert_eq!(listed(&s), marked, "the note isn't finished");
        let note = s.finish_note().added.unwrap();
        // It starts where the highlight does, but ends there too.
        let [cat, sat, mat] = marked;
        assert_eq!(listed(&s), [cat, (note, Some(0)), sat, mat]);
        // Another at the very same place comes after it.
        s.begin_note_at(at);
        s.write_text("again");
        let again = s.finish_note().added.unwrap();
        let all = [cat, (note, Some(0)), (again, Some(0)), sat, mat];
        assert_eq!(listed(&s), all);
        assert_eq!(
            s.list()[1].annotation.note.as_ref().unwrap().text,
            "where it sat"
        );
    }

    #[test]
    fn a_highlight_whose_text_is_gone_is_listed_where_it_was_without_a_page() {
        // Long enough to know the mat by when the cat is gone.
        let night = "on the mat all night long, until the morning came";
        let mut s = session(&["a cat sat", night]);
        let mat = mark(&mut s, "mat");
        let cat = mark(&mut s, "cat");
        settle(&mut s);
        s.change_to(&Lines::new(&["a dog ran", night]), an_edit());
        settle(&mut s);
        let listed: Vec<_> = s.list().iter().map(|l| (l.id, l.page)).collect();
        assert_eq!(listed, [(cat, None), (mat, Some(1))]);
        assert!(s.list()[0].annotation.orphaned);
    }

    struct Dice(u64);

    impl Dice {
        fn below(&mut self, n: usize) -> usize {
            // SplitMix64.
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) % n as u64) as usize
        }

        fn pick<T: Copy>(&mut self, all: &[T]) -> Option<T> {
            (!all.is_empty()).then(|| all[self.below(all.len())])
        }
    }

    /// The letters of a word and the space after it.
    const WORD: usize = 8;

    /// How many words a line has: as many as fit on the page.
    const WORDS: usize = 13;

    /// Line `n`: words that are in no other line.
    fn line(n: usize) -> String {
        let letter = |n: usize| char::from(b'a' + (n % 26) as u8);
        let word = |w: usize| {
            let end = (0..4).map(|i| letter(n * 7 + w * 5 + i * 11));
            let start = [letter(n / 26), letter(n), letter(w)];
            start.into_iter().chain(end).collect::<String>()
        };
        (0..WORDS).map(word).collect::<Vec<_>>().join(" ")
    }

    /// Where a highlight or note is in the lines: which line, and from which
    /// character to which.
    type InLine = (usize, usize, usize);

    /// Highlights and notes, and what they are to be on.
    struct Random {
        s: Open,
        /// Where it is saved, and the seconds that have passed.
        kept: Kept,
        now: f64,
        disk_fails: bool,
        /// Whether it was opened anew: Undo goes no further back.
        reopened: bool,
        dice: Dice,
        /// Whether the lines are one text, or each page its own.
        flows: bool,
        on_page: usize,
        /// The lines there are now, and how many there ever were.
        lines: Vec<usize>,
        made: usize,
        /// Where each was put, one after another: always in the same line.
        put: HashMap<AnnotationId, Vec<InLine>>,
        /// The id and the date of making that each came with.
        records: HashMap<AnnotationId, Record>,
        /// Later each time it is asked for.
        clock: Arc<AtomicU64>,
        /// Where the new note being written was begun.
        begun: Option<InLine>,
        /// The place set last, the line that was first in view, and how many
        /// were on a page then.
        place: Option<(DocPoint, usize, usize)>,
        seed: u64,
        steps: Vec<String>,
        hidden: usize,
        lost: usize,
        waited: usize,
        unsaved: usize,
        /// How many highlights were drawn where they should be.
        marked: usize,
        released: usize,
        /// How often the place was the very point, and how often a line.
        at_point: usize,
        at_line: usize,
    }

    impl Drop for Random {
        fn drop(&mut self) {
            if std::thread::panicking() {
                eprintln!("seed {}: {:#?}", self.seed, self.steps);
            }
        }
    }

    impl Random {
        fn new(seed: u64) -> Self {
            let mut dice = Dice(seed);
            let flows = dice.below(2) == 0;
            let mut random = Self {
                s: session(&[""]),
                kept: Kept::new(),
                now: 0.0,
                disk_fails: false,
                reopened: false,
                dice,
                flows,
                on_page: 1,
                lines: (0..6).collect(),
                made: 6,
                put: HashMap::new(),
                records: HashMap::new(),
                clock: Arc::default(),
                begun: None,
                place: None,
                seed,
                steps: Vec::new(),
                hidden: 0,
                lost: 0,
                waited: 0,
                unsaved: 0,
                marked: 0,
                released: 0,
                at_point: 0,
                at_line: 0,
            };
            random.open();
            random
        }

        /// The text there is now, `on_page` lines on a page.
        fn engine(&self) -> Lines {
            let lines: Vec<_> = self.lines.iter().map(|&n| line(n)).collect();
            let lines: Vec<_> = lines.iter().map(String::as_str).collect();
            if self.flows {
                Lines::flowing(&lines, self.on_page)
            } else {
                let pages: Vec<_> = lines.chunks(self.on_page).map(|p| p.join("\n")).collect();
                Lines::new(&pages.iter().map(String::as_str).collect::<Vec<_>>())
            }
        }

        /// What the file is known by: not by its layout.
        fn key(&self) -> DocKey {
            let pages = if self.flows { 0 } else { self.on_page };
            let contents = format!("{:?} {pages}", self.lines);
            DocKey::of(contents.as_bytes(), Path::new("/papers/a.md"))
        }

        fn paginate(&mut self) {
            self.on_page = 1 + self.dice.below(3);
        }

        /// The app shows these pages, or doesn't have their text yet. What is
        /// made then has no quote before the text thread gets to it.
        fn put_pages(&mut self) {
            if self.dice.below(4) == 0 {
                return;
            }
            for (page, lines) in self.s.lines.pages.clone().iter().enumerate() {
                self.s.put_text(page, page_text(&lines.join("\n")));
            }
        }

        fn lay_out(&mut self) {
            // Only a text that flows has other pages in another layout.
            if self.flows {
                self.paginate();
            }
            self.s.change_to(&self.engine(), Change::LaidOut);
            self.put_pages();
        }

        /// The file is as `lines` now.
        fn edited(&mut self) {
            self.paginate();
            self.s.change_to(&self.engine(), Change::Edited(self.key()));
            self.put_pages();
        }

        /// Opens the document with what is on disk.
        fn open(&mut self) {
            let store = Store::at(self.kept.dir.path());
            let (slot, saved) = store.load(self.key());
            self.s = reading(&self.engine());
            let clock = self.clock.clone();
            self.s
                .set_clock(move || clock.fetch_add(1, Ordering::SeqCst));
            self.s.keep_in(store, slot, saved);
            self.disk_fails = false;
            self.put_pages();
        }

        fn fail_disk(&mut self, steps: Option<usize>) {
            self.s.store().unwrap().fail_after(steps);
            self.disk_fails = steps.is_some();
        }

        /// Closes the document, and opens it anew.
        fn reopen(&mut self) {
            let saved = self.s.save_and_wait(HANG);
            if saved.is_err() {
                assert!(self.disk_fails, "{saved:?}");
                self.unsaved += 1;
                // There is room again. The window stayed open.
                self.fail_disk(None);
                assert_eq!(self.s.save_and_wait(HANG), Ok(()));
            }
            // With the note being written.
            let mut expected = self.s.to_save();
            // The file has the notes after the highlights.
            expected.sort_by_key(|a| !a.is_highlight());
            let (_, on_disk) = Store::at(self.kept.dir.path()).load(self.key());
            let on_disk = on_disk.map_or_else(Vec::new, |state| state.annotations);
            assert_eq!(on_disk, expected);
            self.s.finish_note();
            self.know_new();
            self.begun = None;
            let mut before: Vec<_> = self.s.annotations().iter().collect();
            before.sort_by_key(|(_, a)| !a.is_highlight());
            let put = |(old, _)| self.put[&old].clone();
            let record = |(_, a): &(_, &Annotation)| a.record.clone();
            let records: Vec<_> = before.iter().map(record).collect();
            let put: Vec<_> = before.into_iter().map(put).collect();
            if self.dice.below(3) == 0 {
                // While it is closed.
                self.change_lines();
                self.paginate();
            }
            self.open();
            self.reopened = true;
            let ids = self.s.annotations().ids().to_vec();
            assert_eq!(ids.len(), put.len());
            self.records = ids.iter().copied().zip(records).collect();
            self.put = ids.into_iter().zip(put).collect();
            self.check_place();
        }

        fn caret(&self, line: usize, char: usize) -> Caret {
            let mut at = self.lines.iter().position(|&n| n == line).unwrap();
            for (page, lines) in self.s.lines.pages.iter().enumerate() {
                if at < lines.len() {
                    let before = lines[..at].iter().map(|l| l.chars().count() + 1);
                    let char = before.sum::<usize>() + char;
                    return Caret { page, char };
                }
                at -= lines.len();
            }
            unreachable!("the line is on a page");
        }

        /// Where `annotation` is; `None` if its text is gone. It has to have a
        /// place in this text.
        fn in_line(&self, annotation: &Annotation) -> Option<InLine> {
            if annotation.orphaned {
                return None;
            }
            let (a, b) = (annotation.carets(self.s.locations())).expect("it is on a page");
            let found = self.lines.iter().find_map(|&n| {
                let start = self.caret(n, 0);
                let within = a.page == start.page && b.page == start.page;
                let from = a.char.checked_sub(start.char)?;
                let to = b.char.checked_sub(start.char)?;
                (within && to < WORDS * WORD).then_some((n, from, to))
            });
            Some(found.expect("it is in one line"))
        }

        /// Words with others on both sides, enough to find them by.
        fn words(&mut self, line: usize) -> InLine {
            let end = WORDS - 4;
            let from = 4 + self.dice.below(end - 4);
            let to = from + 1 + self.dice.below(end - from);
            (line, from * WORD, to * WORD - 1)
        }

        /// Words for the highlight `id`, or for a new one. No other was ever
        /// around them or inside them: a highlight that is found again
        /// doesn't go inside one that is there already.
        fn free_words(&mut self, line: usize, id: Option<AnnotationId>) -> Option<InLine> {
            let at = self.words(line);
            let others = self.put.iter().filter(|(other, _)| Some(**other) != id);
            let nested = others.flat_map(|(_, put)| put).any(|other| {
                let inside = |a: &InLine, b: &InLine| b.1 <= a.1 && a.2 <= b.2;
                // A note at a place has no words.
                let is_note = other.1 == other.2;
                other.0 == line && !is_note && (inside(&at, other) || inside(other, &at))
            });
            (!nested).then_some(at)
        }

        fn some_id(&mut self) -> Option<AnnotationId> {
            let shown = (self.s.annotations().iter()).filter(|(_, a)| !a.orphaned && !a.old_place);
            let ids: Vec<_> = shown.map(|(id, _)| id).collect();
            self.dice.pick(&ids)
        }

        /// Whether highlights are known to be on their words.
        fn settled(&self) -> bool {
            !self.s.is_looking()
        }

        fn step(&mut self) {
            let what = self.dice.below(22);
            // A reader sees what they mark, and a highlight that is looked for
            // may still be on other words.
            let id = self.settled().then(|| self.some_id()).flatten();
            let line = self.dice.pick(&self.lines).unwrap();
            let step = match (what, id) {
                (0..=2, _) => {
                    let Some(at) = self.free_words(line, None) else {
                        return;
                    };
                    let (a, b) = (self.caret(line, at.1), self.caret(line, at.2));
                    let id = self.s.add_highlight(a, b, Yellow).unwrap();
                    self.put.insert(id, vec![at]);
                    format!("{id:?} on {at:?}")
                }
                (3, Some(id)) if self.s.annotations().get(id).unwrap().colour.is_some() => {
                    let Some(at) = self.free_words(self.put[&id][0].0, Some(id)) else {
                        return;
                    };
                    let (a, b) = (self.caret(at.0, at.1), self.caret(at.0, at.2));
                    self.s.resize(id, a, b);
                    self.put.get_mut(&id).unwrap().push(at);
                    format!("resize {id:?} to {at:?}")
                }
                (4, Some(id)) => {
                    let colour = self.dice.pick(&[Yellow, Green, Blue]).unwrap();
                    self.s.set_colour(id, colour);
                    format!("{id:?} in {colour:?}")
                }
                (5, Some(id)) => {
                    self.s.remove(id);
                    format!("remove {id:?}")
                }
                (6, Some(id)) => {
                    self.s.begin_note(id);
                    self.begin(None);
                    format!("begin the note of {id:?}")
                }
                (7, _) => {
                    let at = self.words(line);
                    let caret = self.caret(line, at.1);
                    let place = self.s.locations().location(caret.page, caret.char);
                    self.s.begin_note_at(place.unwrap());
                    self.begin(Some((line, at.1, at.1)));
                    format!("begin a note at {:?}", (line, at.1))
                }
                (8, _) => {
                    let text = ["", "one", "two", "three"][self.dice.below(4)];
                    self.s.write_text(text);
                    format!("write {text:?}")
                }
                (9, _) => {
                    self.s.finish_note();
                    "finish the note".into()
                }
                (10 | 11, _) => {
                    let back = self.dice.below(3) > 0;
                    let stepped = if back { self.s.undo() } else { self.s.redo() };
                    self.waited += usize::from(stepped == Stepped::Waits);
                    if let Stepped::Changed(id) = stepped {
                        // It may be the note that this has just finished.
                        self.know(id);
                    }
                    format!("{}: {stepped:?}", if back { "undo" } else { "redo" })
                }
                (12 | 13, _) => {
                    self.edit();
                    format!("edit to {:?}", self.lines)
                }
                (14, _) => {
                    self.lay_out();
                    "lay out".into()
                }
                (16, _) => {
                    self.now += self.dice.below(4) as f64;
                    for id in self.s.update(self.now).stepped {
                        self.know(id);
                    }
                    format!("update at {}", self.now)
                }
                (17, _) => {
                    self.s.save();
                    "save".into()
                }
                (18, _) => {
                    let steps = (!self.disk_fails).then(|| self.dice.below(3));
                    self.fail_disk(steps);
                    format!("the disk fails after {steps:?}")
                }
                (20, _) => {
                    let page = self.dice.below(3);
                    self.s.release_memory(|needed| needed == page);
                    self.released += 1;
                    format!("release memory but for page {page}")
                }
                (21, _) => {
                    let page = self.dice.below(self.s.lines.pages.len());
                    let y = self.dice.below(790) as f32 + 0.1;
                    let p = DocPoint { page, x: 3.3, y };
                    let first = self.dice.below(self.lines.len());
                    let at = Location {
                        part: 0,
                        char: first * (WORDS * WORD),
                    };
                    self.s.set_place(p, self.flows.then_some(at));
                    self.place = Some((p, first, self.on_page));
                    self.check_place();
                    format!("the reader is at {p:?}, line {first}")
                }
                (19, _) => {
                    self.steps.push("close it and open it again".into());
                    self.reopen();
                    format!("it has {:?}", self.lines)
                }
                (_, _) if self.dice.below(3) > 0 => {
                    self.steps.push("take in all answers".into());
                    self.take_in();
                    return self.check();
                }
                // One that came, but isn't put in yet.
                _ if self.s.is_looking() => {
                    until(&mut self.s, Session::has_found);
                    "receive an answer".into()
                }
                _ => return,
            };
            self.steps.push(step);
            self.know_new();
        }

        /// Notes where `id` is, if it is the note that was begun.
        fn know(&mut self, id: AnnotationId) {
            let begun = || vec![self.begun.expect("a note was begun")];
            self.put.entry(id).or_insert_with(begun);
        }

        /// Notes the place of one that finishing a note has added.
        fn know_new(&mut self) {
            for id in self.s.annotations().ids().to_vec() {
                self.know(id);
            }
        }

        /// The note begun is at `at`, if it is new.
        fn begin(&mut self, at: Option<InLine>) {
            // Beginning it has finished the one before.
            self.know_new();
            self.begun = at;
        }

        fn edit(&mut self) {
            self.change_lines();
            self.edited();
        }

        fn change_lines(&mut self) {
            let at = self.dice.below(self.lines.len());
            match self.dice.below(3) {
                0 if self.lines.len() > 2 => {
                    self.lines.remove(at);
                }
                1 => {
                    let line = self.lines.remove(at);
                    let to = self.dice.below(self.lines.len() + 1);
                    self.lines.insert(to, line);
                }
                _ => {
                    // One that was there before, or a new one.
                    let line = self.dice.below(self.made + 1);
                    if !self.lines.contains(&line) {
                        self.made = self.made.max(line + 1);
                        self.lines.insert(at, line);
                    }
                }
            }
        }

        /// Puts in all answers, and carries out what waited for them.
        fn take_in(&mut self) {
            while self.s.is_looking() {
                settle(&mut self.s);
                while self.s.step_waiting().is_some() {}
            }
        }

        /// That each has an id of its own and a date, and keeps them.
        fn check_records(&mut self) {
            let mut ids = HashSet::new();
            for (id, annotation) in self.s.annotations().iter() {
                let now = &annotation.record;
                assert!(now.id.is_some() && ids.insert(&now.id), "{id:?}: {now:?}");
                assert!(now.created.is_some() && now.created <= now.changed);
                let first = self.records.entry(id).or_insert_with(|| now.clone());
                assert_eq!((&now.id, now.created), (&first.id, first.created), "{id:?}");
                assert!(now.changed >= first.changed, "{id:?}");
            }
        }

        /// That each is on the words it was put on, if those are there.
        fn check(&mut self) {
            self.check_records();
            for (id, annotation) in self.s.annotations().iter() {
                if annotation.old_place {
                    // Nothing says where its text is now.
                    assert_eq!(annotation.quote, None, "{id:?} is on other words");
                    self.lost += 1;
                    continue;
                }
                let put = &self.put[&id];
                match self.in_line(annotation) {
                    Some(at) => assert!(put.contains(&at), "{id:?} is on {at:?}, not {put:?}"),
                    None => {
                        assert!(!self.lines.contains(&put[0].0), "{id:?} is hidden: {put:?}");
                        self.hidden += 1;
                    }
                }
            }
            let new = self.s.draft().and_then(Draft::spot);
            if let Some(spot) = new.filter(|spot| !spot.old_place) {
                let begun = self.begun.expect("a note was begun");
                match self.in_line(&spot) {
                    Some(at) => assert_eq!(at, begun, "the new note"),
                    None => assert!(!self.lines.contains(&begun.0), "the new note is hidden"),
                }
            }
            self.check_marks();
            self.check_place();
        }

        /// That the place is where the reader was last.
        fn check_place(&mut self) {
            let Some((p, first, on_page)) = self.place else {
                return;
            };
            let pages = self.s.lines.pages.len();
            let same = !self.flows || on_page == self.on_page;
            // All lines are of one length, so the character starts the line
            // with the same number now.
            let on_line = self.flows && first < self.lines.len();
            let expected = if on_line && (!same || p.page >= pages) {
                self.at_line += 1;
                let y = 92.0 + 14.0 * (first % self.on_page) as f32;
                let page = first / self.on_page;
                Resume::Line(DocPoint { page, x: 0.0, y })
            } else {
                self.at_point += 1;
                let page = p.page.min(pages - 1);
                Resume::Point(DocPoint { page, ..p })
            };
            assert_eq!(self.s.place(), Some(expected));
        }

        /// That each is drawn on its words, on the pages whose text is there.
        fn check_marks(&mut self) {
            let written = self.s.draft().map(|draft| draft.target);
            for page in 0..self.s.lines.pages.len() {
                if matches!(self.s.texts().get(page), PageTextState::Unknown) {
                    continue;
                }
                let expected = self.s.annotations().iter().filter_map(|(id, a)| {
                    let (n, from, to) = (!a.old_place).then(|| self.in_line(a)).flatten()?;
                    let first = self.lines.iter().position(|&line| line == n)?;
                    if first / self.on_page != page {
                        return None;
                    }
                    let y = 92.0 + 14.0 * (first % self.on_page) as f32;
                    let area = |from: usize, to: usize| Rect {
                        x: 72.0 + 5.0 * from as f32,
                        y,
                        width: 5.0 * (to - from) as f32,
                        height: 10.0,
                    };
                    let noted = a.note.is_some() || written == Some(DraftTarget::Note(id));
                    Some(Mark {
                        id,
                        colour: a.colour,
                        areas: a
                            .is_highlight()
                            .then(|| area(from, to))
                            .into_iter()
                            .collect(),
                        icon: noted.then(|| area(to, to)),
                    })
                });
                let expected: Vec<_> = expected.collect();
                let mut marks = self.s.marks_on(page).expect("its text is there");
                // Nothing says where its text is now.
                let known = |id| !self.s.annotations().get(id).unwrap().old_place;
                marks.retain(|mark| known(mark.id));
                assert_eq!(marks, expected, "page {page}");
                for area in marks.iter().flat_map(|mark| &mark.areas) {
                    let (x, y) = (area.x + area.width / 2.0, area.y + 5.0);
                    let found = self.s.mark_at(DocPoint { page, x, y }, 20.0);
                    let found = found.unwrap().expect("there is one");
                    let under = |mark: &Mark| mark.areas.iter().any(|a| a.distance(x, y) == 0.0);
                    assert!(
                        marks.iter().any(|mark| mark.id == found && under(mark)) || !known(found),
                        "{found:?} isn't under the point"
                    );
                    self.marked += 1;
                }
            }
        }

        /// All there are, with all that the reader sees of them.
        fn list(
            &self,
        ) -> Vec<(
            AnnotationId,
            Option<InLine>,
            Option<HighlightColour>,
            String,
        )> {
            let list = self.s.annotations().iter().map(|(id, a)| {
                let note = a.note.as_ref().map_or("", |note| &note.text);
                let at = (!a.old_place).then(|| self.in_line(a).expect("the text is there"));
                (id, at, a.colour, note.to_owned())
            });
            list.collect()
        }

        /// Undoes all, and redoes it.
        fn there_and_back(&mut self) {
            self.steps.push("undo and redo all".into());
            // With all of the text there, all can be seen.
            self.lines = (0..self.made).collect();
            self.edited();
            self.take_in();
            self.s.finish_note();
            self.know_new();
            self.take_in();
            while self.s.can_redo() {
                self.s.redo();
                self.take_in();
            }
            self.check();
            let mut lists = vec![self.list()];
            while self.s.can_undo() {
                assert!(matches!(self.s.undo(), Stepped::Changed(_)));
                self.take_in();
                self.check();
                lists.push(self.list());
            }
            assert!(self.reopened || self.list().is_empty(), "made here");
            while let Some(list) = lists.pop() {
                assert_eq!(self.list(), list);
                assert_eq!(self.s.can_redo(), !lists.is_empty());
                self.s.redo();
                self.take_in();
                self.check();
            }
        }
    }

    /// `NOIDO_SEEDS=0..5000` runs those instead, by hand.
    #[test]
    fn highlights_stay_on_their_words_at_random() {
        let seeds = std::env::var("NOIDO_SEEDS").ok().map(|seeds| {
            let (from, to) = seeds.split_once("..").expect("a range, as 0..5000");
            from.parse().unwrap()..to.parse().unwrap()
        });
        let mut all = [0; 8];
        for seed in seeds.unwrap_or(0..60) {
            let mut random = Random::new(seed);
            for _ in 0..40 {
                random.step();
            }
            random.there_and_back();
            let r = &random;
            let seen = [
                r.hidden, r.lost, r.waited, r.unsaved, r.marked, r.released, r.at_point, r.at_line,
            ];
            for (all, seen) in all.iter_mut().zip(seen) {
                *all += seen;
            }
        }
        assert!(!all.contains(&0), "the steps no longer lead there: {all:?}");
    }
}
