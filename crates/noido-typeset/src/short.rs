//! Text that is nearly always a character or two, without an allocation of
//! its own.

use std::fmt;
use std::ops::Deref;

/// The most bytes kept in place.
const IN_PLACE: usize = 14;

/// The text of a glyph.
#[derive(Clone)]
pub(crate) enum Short {
    /// How many bytes, and the bytes.
    InPlace(u8, [u8; IN_PLACE]),
    /// Boxed twice: a `Box<str>` is as large as the whole of this.
    Longer(Box<Box<str>>),
}

impl Short {
    pub(crate) fn as_str(&self) -> &str {
        match self {
            Self::InPlace(len, bytes) => {
                std::str::from_utf8(&bytes[..usize::from(*len)]).expect("made from a string")
            }
            Self::Longer(text) => text,
        }
    }
}

impl From<&str> for Short {
    fn from(text: &str) -> Self {
        let mut bytes = [0; IN_PLACE];
        match bytes.get_mut(..text.len()) {
            Some(room) => {
                room.copy_from_slice(text.as_bytes());
                Self::InPlace(text.len() as u8, bytes)
            }
            None => Self::Longer(Box::new(text.into())),
        }
    }
}

impl Default for Short {
    fn default() -> Self {
        Self::InPlace(0, [0; IN_PLACE])
    }
}

impl Deref for Short {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq for Short {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl PartialEq<str> for Short {
    fn eq(&self, other: &str) -> bool {
        **self == *other
    }
}

impl PartialEq<&str> for Short {
    fn eq(&self, other: &&str) -> bool {
        **self == **other
    }
}

impl fmt::Debug for Short {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&**self, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_given_back_whatever_its_length() {
        let texts = [
            "",
            "a",
            "\u{ad}",
            "e\u{301}",
            "ffi",
            "\u{1f600}",
            "14 bytes, all.",
        ];
        for text in texts
            .into_iter()
            .chain(["15 bytes of it.", "[a cat on a mat]"])
        {
            let short = Short::from(text);
            assert_eq!(&*short, text);
            assert_eq!(short.clone(), short);
            assert_eq!(format!("{short:?}"), format!("{text:?}"));
        }
        assert_ne!(Short::from("a"), Short::from("b"));
    }

    #[test]
    fn a_text_of_a_few_characters_is_kept_in_place() {
        assert!(matches!(Short::from("14 bytes, all."), Short::InPlace(..)));
        assert!(matches!(Short::from("15 bytes of it."), Short::Longer(_)));
        assert_eq!(size_of::<Short>(), 16);
    }
}
