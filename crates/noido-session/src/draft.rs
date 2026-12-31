//! The note being written.

use noido_core::{Annotation, AnnotationId, HighlightColour, Location, Note, Quote};

/// Text being written in a card: what the document gets when writing ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub target: DraftTarget,
    pub text: String,
    pub colour: Option<HighlightColour>,
    /// A new spot's quote, and what is known of its place, as the annotation
    /// made of it gets them.
    quote: Option<Quote>,
    orphaned: bool,
    old_place: bool,
}

impl Draft {
    pub fn new(target: DraftTarget, text: String) -> Self {
        Self {
            target,
            text,
            colour: None,
            quote: None,
            orphaned: false,
            old_place: false,
        }
    }

    /// The new spot this is for, to be looked for in the document's text with
    /// the annotations there are. Without the text and the colour, which can
    /// change while the answer is on its way.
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
