//! The entries of an array, each by itself: hayro's resolving iterators
//! end at the first reference that can't be resolved, and at the first
//! entry of another kind than asked for, and lose all entries after it. A
//! reference to the page the array was read from is one of the first, and
//! what a link to its own page starts with.

use std::collections::HashMap;

use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::object::{MaybeRef, Object, ObjectIdentifier};

#[cfg(test)]
thread_local! {
    /// How many objects were read for a reference, for the tests.
    pub(crate) static FOLLOWED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Resolves the entries `Array::raw_iter` gives. Each object is read once,
/// however many references there are to it, so that an array of them to one
/// long object can't make it run long.
pub(crate) struct Entries<'a> {
    pdf: &'a Pdf,
    read: HashMap<ObjectIdentifier, Option<Object<'a>>>,
}

impl<'a> Entries<'a> {
    pub(crate) fn new(pdf: &'a Pdf) -> Self {
        Self {
            pdf,
            read: HashMap::new(),
        }
    }

    /// The entry, or the object it refers to; `None` when there is none, or
    /// it can't be read.
    pub(crate) fn object(&mut self, entry: MaybeRef<Object<'a>>) -> Option<Object<'a>> {
        match entry {
            MaybeRef::Ref(r) => {
                let id = ObjectIdentifier::from(r);
                self.read
                    .entry(id)
                    .or_insert_with(|| {
                        #[cfg(test)]
                        FOLLOWED.set(FOLLOWED.get() + 1);
                        self.pdf.xref().get::<Object>(id)
                    })
                    .clone()
            }
            MaybeRef::NotRef(object) => Some(object),
        }
    }
}
