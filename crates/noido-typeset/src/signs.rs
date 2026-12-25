//! Where inline code may break: at the signs that join its parts.

/// The cost of a break after a sign between two parts of code, and after one
/// that is often inside a name.
const BETWEEN: i32 = 100;
const WITHIN: i32 = 200;
/// How many letters and digits a break leaves at least of the word on each
/// of its sides.
const LEAVES: usize = 2;
/// How long the name after a full stop is at least: a shorter one is most
/// often a file's extension, and stays with the file's name.
const NAMED: usize = 6;

/// Where `word`, which has no spaces, may break if it is code, and the cost:
/// the position of the character that starts the next line. Not after a sign
/// that starts a name or is part of an operator, before one that ends
/// something, or inside a number. A backslash starts the next line, as it may
/// start an escape (`\s`), but in a Windows path it ends one.
pub(crate) fn breaks(word: &str) -> Vec<(usize, i32)> {
    let counted = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).count();
    let total = counted(word);
    let windows = has_drive(word);
    let mut out = Vec::new();
    // The letters and digits so far, the character before the run of one
    // sign that ends there, and that sign.
    let mut seen = 0;
    let (mut start, mut last): (Option<char>, Option<char>) = (None, None);
    for (at, next) in word.char_indices() {
        if let Some(sign) = last
            && next != sign
            && let Some(cost) = match next {
                '\\' if !windows => before_backslash(sign),
                _ if sign == '\\' && !windows => None,
                _ => cost(start, sign, next),
            }
            && seen >= LEAVES
            && total - seen >= LEAVES
            && (sign != '.' || next == '\\' || named(&word[at..]))
        {
            out.push((at, cost));
        }
        if last != Some(next) {
            start = last;
        }
        last = Some(next);
        seen += usize::from(next.is_alphanumeric());
    }
    out
}

/// Whether `word` has a Windows path with its drive, as in `C:\Users`.
fn has_drive(word: &str) -> bool {
    word.match_indices(":\\").any(|(at, _)| {
        let mut before = word[..at].chars().rev();
        before.next().is_some_and(|c| c.is_ascii_alphabetic())
            && !before.next().is_some_and(char::is_alphanumeric)
    })
}

/// The cost of a break between `before` and a backslash, if there may be one.
/// Not after a quote, which may be the opening one.
fn before_backslash(before: char) -> Option<i32> {
    let ends = before.is_alphanumeric()
        || matches!(
            before,
            ')' | ']' | '}' | '*' | '+' | '?' | '%' | '.' | '_' | '~' | ',' | ';'
        );
    ends.then_some(BETWEEN)
}

/// Whether `rest` starts with a name that isn't a file's extension.
fn named(rest: &str) -> bool {
    let name = rest.chars().take(NAMED);
    name.filter(|&c| c.is_alphanumeric() || c == '_').count() == NAMED
}

/// The cost of a break between a run of `sign`, which `before` comes before,
/// and `next`, if there may be one.
fn cost(before: Option<char>, sign: char, next: char) -> Option<i32> {
    let before = before?;
    let named = before.is_alphanumeric() || matches!(before, ')' | ']' | '}' | '"' | '\'');
    let digits = before.is_ascii_digit() && next.is_ascii_digit();
    let word = next.is_alphanumeric() || next == '_';
    // What may start the next part, after a sign that ends one.
    let part = word
        || matches!(
            next,
            '.' | '-' | '$' | '~' | '@' | '#' | '%' | '&' | '*' | '(' | '[' | '{' | '<'
        );
    match sign {
        // Not after one that starts a path, as in `=/usr`.
        '/' | '\\' => {
            let after = named || matches!(before, ':' | '.' | '~' | '*' | '>' | '_' | '-');
            (after && part).then_some(BETWEEN)
        }
        ';' | '|' => part.then_some(BETWEEN),
        ',' => (part && !digits).then_some(BETWEEN),
        ':' => (part && !digits).then_some(BETWEEN),
        // Not in Perl's `=~`.
        '=' if next == '~' => None,
        '=' => (named && (part || matches!(next, '/' | '"' | '\''))).then_some(BETWEEN),
        '?' | '&' => (named && word).then_some(BETWEEN),
        '.' => (named && word && !digits).then_some(WITHIN),
        '_' | '+' | '@' => (named && next.is_alphanumeric()).then_some(WITHIN),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `word` with a bar at each place it may break.
    fn broken(word: &str) -> String {
        let mut out = String::new();
        let mut from = 0;
        for (at, _) in breaks(word) {
            out.push_str(&word[from..at]);
            out.push('|');
            from = at;
        }
        out + &word[from..]
    }

    #[test]
    fn code_breaks_after_the_signs_between_its_parts() {
        for expected in [
            "crates/|noido-core/|src/|{lib.rs,|main.rs}",
            "std::|collections::|HashMap",
            "CFBundle_|Executable=|noido",
            "https://|www.|example.org/|find?|page=|12&|size=|40",
            "alpha,|beta;|gamma",
            "--path=|/usr/|local",
            "key:|value",
            "user@|host.|company",
            // After a backslash in a Windows path, else before it: it may
            // start an escape.
            "C:\\Users\\|name",
            "\"C:\\Users\\|name\\|noido\"",
            "crates|\\noido",
            "%APPDATA%|\\noido",
            "\\d+\\s*|\\w+|\\.toml",
            "alpha|\\nbeta,|\\tgamma",
            "alpha|\\\\nbeta",
            // Not a drive: a name before the colon.
            "\"key:\\nvalue|\\nother\"",
            // An escape needs no long name after a full stop.
            "name.|\\foo",
            "name().|another().|further()",
            "iter::|<Vec>",
            "some/|.config/|name",
            "some/|*.rs",
            "שלום/|עולם",
        ] {
            let word = expected.replace('|', "");
            assert_eq!(broken(&word), expected, "{word}");
        }
        assert_eq!(broken("aa||bb"), "aa|||bb");
    }

    #[test]
    fn code_does_not_break_in_a_name_a_number_or_an_operator() {
        for whole in [
            "",
            "/",
            "name",
            "/usr",
            "./name",
            "../name",
            "~/name",
            ".config",
            "__init__",
            "--flag",
            "@name",
            "1.25",
            "10,000",
            "12:30",
            "0..10",
            "aa!=bb",
            "aa<=bb",
            "aa=>bb",
            "aa+=bb",
            "aa->bb",
            "aa=~bb",
            "name\\n",
            // Nor between a quote, which may be the opening one, and an escape.
            "print(\"\\nHello\")",
            "print('\\nHello')",
            "name/",
            "name::",
            "(name.)",
            "\"name,\"",
            // Nothing alone on either side.
            "a/name",
            "name.c",
            "settings.toml",
            "Info.plist",
            "name/a.",
            "x=1",
        ] {
            assert_eq!(broken(whole), whole);
        }
    }

    #[test]
    fn a_path_would_rather_break_at_its_slash_than_in_a_name() {
        let cost = |word: &str| breaks(word)[0].1;
        assert!(cost("aa/bb") < cost("aa_bb"));
        assert!(cost("aa/bb") < cost("aa.others"));
        assert_eq!(cost("aa/bb"), cost("aa::bb"));
    }
}
