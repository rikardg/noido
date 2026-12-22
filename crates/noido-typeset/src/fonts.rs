//! The bundled fonts, unpacked once, and the parley context that knows only
//! them.

use std::io::Read;
use std::sync::{Arc, OnceLock};

use flate2::read::ZlibDecoder;
use icu_properties::CodePointSetData;
use icu_properties::props::EmojiPresentation;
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
    /// The parley font stack, in CSS list syntax. Text goes on to the code
    /// font, for the plain signs (✓ ☐ ⚠) no text font has. The emoji font
    /// is last, so that what any other font has looks as it does there: it
    /// has digits too, and signs such as ⚠ and ©. What is an emoji first
    /// is asked for from it all the same: see [`Fonts::emoji_first`].
    pub(crate) fn stack(self) -> &'static str {
        match self {
            Family::Body => {
                "Libron, Libertinus Serif, NewComputerModern, Monaspace Neon, Noto Emoji"
            }
            Family::Heading => {
                "Libertinus Sans, Libertinus Serif, NewComputerModern, Monaspace Neon, \
                 Noto Emoji"
            }
            Family::Code => "Monaspace Neon, NewComputerModern, Noto Emoji",
        }
    }

    /// The first family of the stack: the one letters are set in.
    pub(crate) fn first(self) -> &'static str {
        let stack = self.stack();
        stack.split_once(',').map_or(stack, |(first, _)| first)
    }

    /// Whether this stack takes only signs from `face`, not text.
    pub(crate) fn only_signs_from(self, face: FaceId) -> bool {
        is_emoji(face) || (self != Family::Code && family_of(face) == Family::Code.first())
    }
}

/// An index into the unpacked faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FaceId(pub u16);

/// The family of the emoji font: one face, one colour.
pub(crate) const EMOJI: &str = "Noto Emoji";

/// The name of a face's family.
fn family_of(face: FaceId) -> &'static str {
    noido_fonts::faces()[usize::from(face.0)].family
}

/// The width of `c` in the first face of `family`, in ems.
fn advance_em(faces: &[Arc<Vec<u8>>], family: &str, c: char) -> Option<f32> {
    let at = noido_fonts::faces()
        .iter()
        .position(|f| f.family == family)?;
    let font = FontRef::new(&faces[at]).ok()?;
    let id = font.charmap().map(c)?;
    font.glyph_metrics(Size::new(1.0), LocationRef::default())
        .advance_width(id)
}

/// Whether `face` is the emoji font's.
pub(crate) fn is_emoji(face: FaceId) -> bool {
    family_of(face) == EMOJI
}

/// The bundled faces, inflated, and a font collection holding them and
/// nothing else (no system fonts).
pub(crate) struct Fonts {
    collection: Collection,
    faces: Vec<Arc<Vec<u8>>>,
    /// The share of its size at which an emoji is two columns of code wide,
    /// as in a terminal.
    pub(crate) code_emoji: f32,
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
        // Every glyph of the emoji font that takes room takes the same.
        let column = advance_em(&faces, Family::Code.first(), '0');
        let emoji = advance_em(&faces, EMOJI, '\u{2705}');
        let code_emoji = match (column, emoji) {
            (Some(column), Some(emoji)) if emoji > 0.0 => 2.0 * column / emoji,
            _ => 1.0,
        };
        Fonts {
            collection,
            faces,
            code_emoji,
        }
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

    /// The emoji font, if `c` is asked for from it although another font
    /// has it: an emoji looks as its neighbours do, whoever else draws it.
    pub(crate) fn emoji_first(&self, c: char) -> Option<&'static str> {
        static FIRST: OnceLock<Vec<char>> = OnceLock::new();
        let first = || FIRST.get_or_init(|| self.shared_emoji());
        (!c.is_ascii() && first().binary_search(&c).is_ok()).then_some(EMOJI)
    }

    /// The emoji that both the emoji font and another font have, in order:
    /// those Unicode shows as emoji by default, and `FELLOWS`.
    fn shared_emoji(&self) -> Vec<char> {
        let charmaps = |emoji: bool| {
            (0..self.faces.len() as u16)
                .map(FaceId)
                .filter(move |&f| (family_of(f) == EMOJI) == emoji)
                .filter_map(|f| Some(FontRef::new(self.data(f)).ok()?.charmap()))
                .collect::<Vec<_>>()
        };
        let (emoji, others) = (charmaps(true), charmaps(false));
        let mut shared: Vec<char> = CodePointSetData::new::<EmojiPresentation>()
            .iter_ranges()
            .flatten()
            .filter_map(char::from_u32)
            .chain(FELLOWS)
            .filter(|&c| emoji.iter().any(|m| m.map(c).is_some()))
            .filter(|&c| others.iter().any(|m| m.map(c).is_some()))
            .collect();
        shared.sort_unstable();
        shared
    }
}

/// The emoji of the code font that Unicode shows as text by default, but
/// whose fellows (➡ 🆎 ⏩) are the emoji font's.
const FELLOWS: [char; 13] = [
    '⏭', '⏮', '⏯', '⏸', '⏹', '⏺', '⬅', '⬆', '⬇', '🅰', '🅱', '🅾', '🅿',
];

/// The bundled fonts, unpacked on the first call.
pub(crate) fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(Fonts::unpack)
}

#[cfg(test)]
mod tests {
    use super::*;
    use parley::{FontFamily, LayoutContext, StyleProperty};
    use skrifa::string::StringId;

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

    /// The copyright notice inside a font file.
    fn copyright_in(face: FaceId) -> String {
        let font = FontRef::new(fonts().data(face)).expect("a font");
        font.localized_strings(StringId::COPYRIGHT_NOTICE)
            .english_or_first()
            .map(|s| s.to_string())
            .unwrap_or_default()
    }

    /// `text` with one space for each run of blanks, and one kind of dash:
    /// the copies of the OFL differ in both.
    fn plain(text: &str) -> String {
        let words: Vec<&str> = text.split_whitespace().collect();
        words.join(" ").replace(" -- ", " \u{2014} ")
    }

    #[test]
    fn the_notices_carry_the_licence_of_every_bundled_font() {
        const OFL: &str = "SIL OPEN FONT LICENSE Version 1.1";
        const GPL: &str = "GNU GENERAL PUBLIC LICENSE";
        let notices = include_str!("../../../THIRD-PARTY.md");
        let all = plain(notices);
        for (i, face) in noido_fonts::faces().iter().enumerate() {
            let family = face.family;
            let licence = noido_fonts::licences()
                .iter()
                .find(|l| l.family == family)
                .unwrap_or_else(|| panic!("{family} has no licence"));
            // Its own section: the heading may space the name.
            let section = notices
                .split("\n### ")
                .skip(1)
                .find(|s| {
                    let heading = s.lines().next().unwrap_or_default();
                    heading.replace(' ', "") == family.replace(' ', "")
                })
                .unwrap_or_else(|| panic!("THIRD-PARTY.md has no section on {family}"));
            let section = plain(section);
            let has = |text: &str| section.contains(plain(text).as_str());

            if let Some(at) = licence.text.find(OFL) {
                // The copyright and the reserved names are the font's own,
                // the text after them is there once for all.
                let (own, shared) = licence.text.split_at(at);
                let own = own.trim_end().trim_end_matches('-');
                assert!(own.contains("(c)") || own.contains('©') || own.contains("Copyright"));
                assert!(has(own), "{family}: its copyright notice");
                assert!(all.contains(&plain(shared)), "{family}: the OFL");
            } else if copyright_in(FaceId(i as u16)).contains("GUST Font License") {
                // Its file says which fonts have which licence, then quotes
                // the GPL, which is for others than the bundled ones. The
                // copyright is in the fonts.
                let own = licence.text.split(GPL).next().unwrap_or_default();
                assert!(has(own), "{family}: which licence it has");
                let copyright = copyright_in(FaceId(i as u16));
                assert!(has(&copyright), "{family}: {copyright}");
                for part in [
                    "of the GUST Font License.",
                    "LPPL Version 1.3c 2008-05-04",
                    "CONDITIONS ON DISTRIBUTION AND MODIFICATION",
                    "There is no warranty for the Work.",
                ] {
                    assert!(all.contains(part), "{family}: {part}");
                }
            } else {
                assert!(has(licence.text), "{family}: its licence");
            }
        }
    }

    #[test]
    fn the_emoji_asked_for_first_are_those_another_font_has() {
        // The clock faces by their first and last.
        let some = "⏩⏪⏫⏬⏭⏮⏯⏸⏹⏺◽◾♈♓⚡⚪⚫⛔⬅⬆⬇⬛⬜⭐⭕🅰🅱🅾🅿🌕🐛🔒🔓🕐🕧😐🚭";
        assert!(some.chars().all(|c| fonts().emoji_first(c).is_some()));
        assert_eq!(fonts().shared_emoji().len(), 69);
        // The plain signs, and what only the emoji font has.
        for c in "✓✗☐☑⚠✔✖★©™→♥1#*a ✅➡🔑".chars() {
            assert!(fonts().emoji_first(c).is_none(), "{c}");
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
