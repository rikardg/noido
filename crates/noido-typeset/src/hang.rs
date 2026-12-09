//! Hanging punctuation: how far a character at a line's edge may reach
//! into the margin, so that the edge looks straight to the eye.

#[cfg(test)]
thread_local! {
    /// Tests set this to set lines with nothing hanging, to compare.
    pub(crate) static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The share of a character's advance that hangs past a line's start and
/// past its end: microtype's defaults, its `default` and `T1-default`
/// protrusion sets (`microtype.cfg`), in thousandths. With OpenType fonts
/// (LuaLaTeX, XeLaTeX) microtype uses these for italic too.
pub(crate) fn shares(ch: char) -> (f32, f32) {
    #[cfg(test)]
    if OFF.get() {
        return (0.0, 0.0);
    }
    let (start, end): (u16, u16) = match ch {
        'A' | 'T' | 'V' | 'W' | 'X' | 'Y' | 'v' | 'w' | 'x' | '1' | '4' | '7' => (50, 50),
        'F' | 'K' | 'L' | 'k' | 'r' | 'y' => (0, 50),
        'J' | 'Æ' => (50, 0),
        '.' => (0, 700),
        ',' | ':' => (0, 500),
        ';' => (0, 300),
        '!' | '?' => (0, 100),
        '@' | '%' => (50, 50),
        '~' => (200, 250),
        '*' => (200, 200),
        '+' => (250, 250),
        '(' => (100, 0),
        ')' => (0, 200),
        '/' | '\\' => (100, 200),
        '_' => (100, 100),
        // The hyphen, as typed and as Unicode's hyphen and non-breaking
        // hyphen.
        '-' | '\u{2010}' | '\u{2011}' => (500, 500),
        '\u{2013}' => (200, 200),
        '\u{2014}' => (150, 150),
        '\u{2018}' | '\u{2019}' => (300, 400),
        '\u{201c}' | '\u{201d}' => (300, 300),
        '\u{201a}' | '\u{201e}' => (400, 400),
        '\u{2039}' => (400, 300),
        '\u{203a}' => (300, 400),
        '\u{ab}' | '\u{bb}' => (200, 200),
        '\u{a1}' | '\u{bf}' => (100, 0),
        '{' => (400, 200),
        '}' => (200, 400),
        '<' => (200, 100),
        '>' => (100, 200),
        _ => (0, 0),
    };
    (f32::from(start) / 1000.0, f32::from(end) / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shares_are_microtypes_defaults() {
        for (ch, want) in [
            ('.', (0.0, 0.7)),
            (',', (0.0, 0.5)),
            (':', (0.0, 0.5)),
            (';', (0.0, 0.3)),
            ('?', (0.0, 0.1)),
            ('-', (0.5, 0.5)),
            ('\u{2010}', (0.5, 0.5)),
            ('\u{2013}', (0.2, 0.2)),
            ('\u{2014}', (0.15, 0.15)),
            ('(', (0.1, 0.0)),
            (')', (0.0, 0.2)),
            ('\u{201c}', (0.3, 0.3)),
            ('\u{2019}', (0.3, 0.4)),
            ('\u{201e}', (0.4, 0.4)),
            ('\u{ab}', (0.2, 0.2)),
            ('A', (0.05, 0.05)),
            ('J', (0.05, 0.0)),
            ('r', (0.0, 0.05)),
            ('7', (0.05, 0.05)),
            ('e', (0.0, 0.0)),
            ('\u{fffc}', (0.0, 0.0)),
        ] {
            assert_eq!(shares(ch), want, "{ch:?}");
        }
    }
}
