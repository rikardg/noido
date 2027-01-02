//! The note being written.

use noido_core::{Annotation, AnnotationId, HighlightColour, Location, Note, Quote, Seconds};

/// Text being written in a card: what the document gets when writing ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub target: DraftTarget,
    pub text: String,
    pub colour: Option<HighlightColour>,
    /// The id that a new note gets: the same at each save while it is written.
    pub(crate) id: String,
    pub(crate) begun: Seconds,
    /// When its text or colour last changed.
    pub(crate) written: Seconds,
    /// A new spot's quote, and what is known of its place, as the annotation
    /// made of it gets them.
    quote: Option<Quote>,
    orphaned: bool,
    old_place: bool,
}

impl Draft {
    /// One begun at `now`.
    pub(crate) fn new(target: DraftTarget, text: String, id: String, now: Seconds) -> Self {
        Self {
            target,
            text,
            colour: None,
            id,
            begun: now,
            written: now,
            quote: None,
            orphaned: false,
            old_place: false,
        }
    }

    /// The new spot this is for, to be looked for in the document's text with
    /// the annotations there are. Without the text, the colour and the
    /// dates, which can change while the answer is on its way.
    pub fn spot(&self) -> Option<Annotation> {
        let DraftTarget::NewSpot(at) = self.target else {
            return None;
        };
        Some(Annotation {
            quote: self.quote.clone(),
            orphaned: self.orphaned,
            old_place: self.old_place,
            ..Annotation::spot(at, Note::new(""))
        })
    }

    /// Takes in where [`spot`](Self::spot) was found.
    pub fn found(&mut self, spot: Annotation) {
        self.target = DraftTarget::NewSpot(spot.span().0);
        self.quote = spot.quote;
        self.orphaned = spot.orphaned;
        self.old_place = spot.old_place;
    }
}

/// Where a draft goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DraftTarget {
    /// The note of this annotation, made if it has none.
    Note(AnnotationId),
    /// A new note at a spot, made when its text isn't empty.
    NewSpot(Location),
}
