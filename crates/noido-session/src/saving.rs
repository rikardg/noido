//! Saving the state of the open document.

use noido_state::{DocState, Slot, Store};

/// Seconds the view must stay unchanged before its state is saved.
pub const SAVE_DELAY: f64 = 2.0;

/// Saves the state of the open document.
pub struct Persistence {
    pub store: Store,
    pub slot: Slot,
    pub saved: Option<DocState>,
    /// A state not saved yet, and the time it was first seen.
    pub changed: Option<(DocState, f64)>,
    /// Whether a failed save was already reported.
    pub warned: bool,
    /// Why the state couldn't even be written out for the store, until it
    /// can.
    pub unqueued: Option<String>,
}

impl Persistence {
    /// Saves `state` once it has been unchanged for [`SAVE_DELAY`] at `now`;
    /// otherwise returns how long until then. The store writes on a thread
    /// of its own: while a write is under way the delay is reported too, so
    /// the app wakes to hear whether it failed. A failed one is saved again
    /// once the state has settled again: nothing else would wake the app.
    pub fn update(&mut self, state: DocState, now: f64) -> Option<f64> {
        if self.store.take_failure(&self.slot) {
            // Not on disk after all.
            self.saved = None;
        }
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
        // Either way the app wakes again: to hear how the write went, or
        // to try again.
        let _ = self.save(state);
        Some(SAVE_DELAY)
    }

    /// Queues `state` for writing, and says whether it was queued.
    pub fn save(&mut self, state: DocState) -> bool {
        match self.store.save(&self.slot, &state) {
            Ok(()) => {
                self.saved = Some(state);
                self.changed = None;
                self.unqueued = None;
                true
            }
            Err(e) => {
                if !self.warned {
                    eprintln!("noido: cannot save view state: {e}");
                    self.warned = true;
                }
                // Not left marked saved, so the state is written once it has
                // settled again; with the clock started again it is not tried
                // every frame.
                self.changed = None;
                self.unqueued = Some(e.to_string());
                false
            }
        }
    }
}
