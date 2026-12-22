//! The bundled fonts, unpacked once, and the parley context that knows only
//! them.

use std::io::Read;
use std::sync::{Arc, OnceLock};

use flate2::read::ZlibDecoder;
use parley::FontContext;
use parley::fontique::{Blob, Collection, CollectionOptions};
use skrifa::instance::{LocationRef, Size};
use skrifa::{FontRef, MetadataProvider};

/// The families the house style sets, each with its fallbacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Family {
    Body,
    Heading,
    Code,
}

impl Family {
    /// The parley font stack, in CSS list syntax. Text ends with the code
    /// font, for the plain signs (✓ ☐ ⚠) no text font has.
    pub(crate) fn stack(self) -> &'static str {
        match self {
            Family::Body => "Libron, Libertinus Serif, NewComputerModern, Monaspace Neon",
            Family::Heading => {
                "Libertinus Sans, Libertinus Serif, NewComputerModern, Monaspace Neon"
            }
            Family::Code => "Monaspace Neon, NewComputerModern",
        }
    }

    /// The first family of the stack: the one letters are set in.
    fn first(self) -> &'static str {
        let stack = self.stack();
        stack.split_once(',').map_or(stack, |(first, _)| first)
    }

    /// Whether this stack takes only signs from `face`, not text.
    pub(crate) fn only_signs_from(self, face: FaceId) -> bool {
        self != Family::Code && family_of(face) == Family::Code.first()
    }
}

/// An index into the unpacked faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FaceId(pub u16);

/// The name of a face's family.
fn family_of(face: FaceId) -> &'static str {
    noido_fonts::faces()[usize::from(face.0)].family
}

/// The bundled faces, inflated, and a font collection holding them and
/// nothing else (no system fonts).
pub(crate) struct Fonts {
    collection: Collection,
    faces: Vec<Arc<Vec<u8>>>,
}

impl Fonts {
    fn unpack() -> Self {
        let mut collection = Collection::new(CollectionOptions {
            shared: false,
            system_fonts: false,
        });
        let mut faces = Vec::new();
        for face in noido_fonts::faces() {
            let mut data = Vec::new();
            ZlibDecoder::new(face.deflated)
                .read_to_end(&mut data)
                .expect("a bundled font inflates");
            let data = Arc::new(data);
            collection.register_fonts(Blob::new(data.clone()), None);
            faces.push(data);
        }
        Fonts { collection, faces }
    }

    /// A parley font context that knows the bundled fonts only. It starts
    /// with an empty source cache: keep one per layout pass, not one per
    /// paragraph.
    pub(crate) fn context(&self) -> FontContext {
        FontContext {
            collection: self.collection.clone(),
            source_cache: Default::default(),
        }
    }

    /// Which face a shaped run's font data is: the data parley hands back
    /// is the registered buffer itself.
    pub(crate) fn face_of(&self, data: &[u8]) -> Option<FaceId> {
        let i = self
            .faces
            .iter()
            .position(|f| std::ptr::eq(f.as_ptr(), data.as_ptr()) && f.len() == data.len())
            .or_else(|| self.faces.iter().position(|f| f.as_slice() == data))?;
        Some(FaceId(i as u16))
    }

    /// How far the letters of a stack reach above and below the baseline
    /// at `size`, by its first family's own measure (its faces share it).
    pub(crate) fn extent(&self, family: Family, size: f32) -> Option<(f32, f32)> {
        let first = (0..self.faces.len() as u16)
            .map(FaceId)
            .find(|&f| family_of(f) == family.first())?;
        let metrics = FontRef::new(self.data(first))
            .ok()?
            .metrics(Size::new(size), LocationRef::default());
        Some((metrics.ascent.abs(), metrics.descent.abs()))
    }

    /// The font file's bytes.
    pub(crate) fn data(&self, face: FaceId) -> &[u8] {
        &self.faces[usize::from(face.0)]
    }
}

/// The bundled fonts, unpacked on the first call.
pub(crate) fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(Fonts::unpack)
}

#[cfg(test)]
mod tests {
    use super::*;
    use parley::{FontFamily, LayoutContext, StyleProperty};

    /// The font data of the first run of "a" shaped with `stack`.
    fn shape_a(stack: &str) -> Option<Vec<u8>> {
        let mut font_cx = fonts().context();
        let mut layout_cx: LayoutContext<()> = LayoutContext::new();
        let mut b = layout_cx.ranged_builder(&mut font_cx, "a", 1.0, true);
        b.push_default(StyleProperty::FontFamily(FontFamily::from(stack)));
        let mut layout = b.build("a");
        layout.break_all_lines(None);
        let line = layout.lines().next()?;
        let run = line.runs().next()?;
        Some(run.font().data.data().to_vec())
    }

    #[test]
    fn fonts_unpack_once() {
        assert!(std::ptr::eq(fonts(), fonts()));
    }

    /// The bundled family a font file belongs to.
    fn family_of(data: &[u8]) -> Option<&'static str> {
        fonts().face_of(data).map(super::family_of)
    }

    #[test]
    fn every_family_stack_resolves_to_its_first_family() {
        for (family, first) in [
            (Family::Body, "Libron"),
            (Family::Heading, "Libertinus Sans"),
            (Family::Code, "Monaspace Neon"),
        ] {
            let data = shape_a(family.stack()).expect("a run");
            assert_eq!(family_of(&data), Some(first), "{family:?}");
        }
    }

    #[test]
    fn no_system_font_is_seen() {
        // A family that isn't bundled shapes nothing on its own, so a test
        // of it alone passes vacuously: a bundled one after it shows the
        // system families were passed over, not found.
        let data = shape_a("Helvetica, sans-serif, Libron").expect("a run");
        assert_eq!(family_of(&data), Some("Libron"));
    }
}
