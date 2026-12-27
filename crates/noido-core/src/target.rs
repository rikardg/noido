//! What noido is asked to open: a path, or a `file:` or `noido:` link to a
//! page or a named place (RFC 8118 fragments, `#page=12`), or to a place in
//! text that reflows (`#page=12&at=3.456`).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use noido_engine::Location;
pub use noido_engine::Target;
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use url::Url;

/// A document to open, and where in it.
#[derive(Debug, PartialEq)]
pub struct Opening {
    pub path: PathBuf,
    pub target: Option<Target>,
}

/// The schemes read as links; anything else is a plain path.
const SCHEMES: [&str; 2] = ["file://", "noido://"];

/// What is encoded in a fragment value: enough that it parses back.
const FRAGMENT_VALUE: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'&')
    .add(b'=')
    .add(b'<')
    .add(b'>')
    .add(b'`');

/// Reads the command line's document argument: a `file://` or `noido://`
/// link, or else a plain path taken as is.
pub fn parse_argument(arg: &OsStr) -> Result<Opening, String> {
    let plain = || Opening {
        path: PathBuf::from(arg),
        target: None,
    };
    let Some(text) = arg.to_str() else {
        return Ok(plain());
    };
    let Some(scheme) = SCHEMES.iter().find(|scheme| {
        text.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    }) else {
        if other_scheme(text) {
            return Err(format!("{text}: only local files can be opened"));
        }
        return Ok(plain());
    };
    let not_local = || format!("{text}: not a local file");
    // A noido: link is a file: link with the scheme swapped.
    let file = format!("file://{}", &text[scheme.len()..]);
    let url = Url::parse(&file).map_err(|_| not_local())?;
    if url.query().is_some() {
        return Err(format!(
            "{text}: has a ?…, which a file link can't; encode ? in the file name as %3F"
        ));
    }
    let path = url.to_file_path().map_err(|()| not_local())?;
    Ok(Opening {
        path,
        target: url.fragment().and_then(parse_fragment),
    })
}

/// Whether `text` starts with a URI scheme and `//` (RFC 3986: a letter,
/// then letters, digits, `+`, `-` or `.`): a link, as file names hardly
/// ever are.
fn other_scheme(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    rest.starts_with("//")
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// The target in an RFC 8118 fragment (without the `#`); `None` when it
/// names none that noido understands. Parameters are taken left to right;
/// a later one replaces an earlier one, and ones not understood are skipped.
/// `at` is noido's own: with a page, the place in text that reflows. It
/// may stand before the page or after it.
pub fn parse_fragment(fragment: &str) -> Option<Target> {
    // The last parameter that parses wins: look from the end.
    let parameters = || {
        fragment.rsplit(['&', '#']).filter_map(|parameter| {
            let (name, value) = parameter.split_once('=')?;
            Some((name, percent_decode_str(value).decode_utf8_lossy()))
        })
    };
    let target = parameters().find_map(|(name, value)| match name {
        "page" => match value.parse::<usize>() {
            Ok(page @ 1..) => Some(Target::Page(page - 1)),
            _ => None,
        },
        "nameddest" if !value.is_empty() => Some(Target::Named(value.into_owned())),
        _ => None,
    })?;
    let at = parameters().find_map(|(name, value)| match name {
        "at" => parse_location(&value),
        _ => None,
    });
    Some(match (target, at) {
        (Target::Page(page), Some(at)) => Target::Text { page, at },
        (target, _) => target,
    })
}

/// A part and a character in it, both from 0: `7.1234`.
fn parse_location(text: &str) -> Option<Location> {
    let (part, char) = text.split_once('.')?;
    Some(Location {
        part: part.parse().ok()?,
        char: char.parse().ok()?,
    })
}

/// `target` as a fragment, without the `#`.
pub fn to_fragment(target: &Target) -> String {
    match target {
        Target::Page(page) => format!("page={}", page + 1),
        Target::Named(name) => format!("nameddest={}", utf8_percent_encode(name, FRAGMENT_VALUE)),
        Target::Text { page, at } => format!("page={}&at={}.{}", page + 1, at.part, at.char),
    }
}

/// The `noido:` link to `target` in the document at `path`; `None` for a
/// relative path.
pub fn place_link(path: &Path, target: &Target) -> Option<String> {
    let file = Url::from_file_path(path).ok()?;
    // Encoded too, so the link survives as a Markdown link's target.
    let link = format!("{file}#{}", to_fragment(target));
    let link = link.replace('(', "%28").replace(')', "%29");
    Some(format!("noido:{}", link.strip_prefix("file:")?))
}

/// [`place_link`] as a Markdown link labelled with `name` (the file name)
/// and the page, `[Some Book, p. 51](noido:///…#page=51)`, or for a place
/// in text the `heading` it is under, if there is one:
/// `[Some Book, Chapter 7](noido:///…#page=51&at=7.1234)`.
pub fn markdown_link(
    path: &Path,
    name: &str,
    target: &Target,
    heading: Option<&str>,
) -> Option<String> {
    let link = place_link(path, target)?;
    let mut label = escaped(&one_line(without_ending(name)));
    let place = match target {
        Target::Page(page) => Some(format!("p. {}", page + 1)),
        Target::Text { .. } => heading
            .map(|heading| escaped(&shortened(one_line(heading))))
            .filter(|heading| !heading.is_empty()),
        Target::Named(_) => None,
    };
    if let Some(place) = place {
        label.push_str(", ");
        label.push_str(&place);
    }
    Some(format!("[{label}]({link})"))
}

/// The endings left out of a document's name in a label.
const ENDINGS: [&str; 5] = ["pdf", "epub", "md", "markdown", "txt"];

/// The most characters of a heading that a label shows.
const HEADING_CHARS: usize = 80;

/// `name` without its ending, if it is one of [`ENDINGS`].
fn without_ending(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, ending))
            if !stem.is_empty() && ENDINGS.iter().any(|e| ending.eq_ignore_ascii_case(e)) =>
        {
            stem
        }
        _ => name,
    }
}

/// `text` with one space for each run of white space and control
/// characters, and none around it: a blank line would end the label.
fn one_line(text: &str) -> String {
    text.split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `text` cut after [`HEADING_CHARS`] characters, with an ellipsis, if it
/// is longer.
fn shortened(text: String) -> String {
    match text.char_indices().nth(HEADING_CHARS) {
        Some((cut, _)) => format!("{}…", text[..cut].trim_end()),
        None => text,
    }
}

/// `text` for a Markdown link's label: brackets would end it, code and HTML
/// starting in it would swallow its end, and the rest would change how it
/// reads.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut before = None;
    for (at, c) in text.char_indices() {
        let after = &text[at + c.len_utf8()..];
        let special = match c {
            '\\' | '[' | ']' | '`' | '<' | '*' | '~' => true,
            // One within a word is only itself.
            '_' => {
                !(before.is_some_and(char::is_alphanumeric)
                    && after.starts_with(char::is_alphanumeric))
            }
            '&' => starts_an_entity(after),
            _ => false,
        };
        if special {
            out.push('\\');
        }
        out.push(c);
        before = Some(c);
    }
    out
}

/// Whether `after`, which follows an `&`, makes a character of it, as in
/// `&amp;` or `&#38;`.
fn starts_an_entity(after: &str) -> bool {
    after.split_once(';').is_some_and(|(name, _)| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '#')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arg: &str) -> Result<Opening, String> {
        parse_argument(OsStr::new(arg))
    }

    fn opening(path: &str, target: Option<Target>) -> Opening {
        Opening {
            path: PathBuf::from(path),
            target,
        }
    }

    #[test]
    fn plain_path_is_taken_as_is() {
        for arg in [
            "dir/a#page=3.pdf",
            "noido:x.pdf",
            "file:/abs.pdf",
            "a%20b.pdf",
        ] {
            assert_eq!(parse(arg), Ok(opening(arg, None)), "{arg}");
        }
    }

    // These use Unix paths; on Windows a file: path has a drive letter.
    #[cfg(unix)]
    #[test]
    fn file_uri_with_page() {
        assert_eq!(
            parse("file:///home/u/my%20doc.pdf#page=3"),
            Ok(opening("/home/u/my doc.pdf", Some(Target::Page(2))))
        );
    }

    #[cfg(unix)]
    #[test]
    fn file_uri_without_fragment() {
        assert_eq!(
            parse("file:///home/u/x.pdf"),
            Ok(opening("/home/u/x.pdf", None))
        );
    }

    #[cfg(unix)]
    #[test]
    fn noido_uri_is_the_same() {
        let expected = Ok(opening("/home/u/x.pdf", Some(Target::Page(2))));
        assert_eq!(parse("noido:///home/u/x.pdf#page=3"), expected);
        assert_eq!(parse("NOIDO:///home/u/x.pdf#page=3"), expected);
        assert_eq!(parse("File:///home/u/x.pdf#page=3"), expected);
    }

    #[cfg(unix)]
    #[test]
    fn localhost_is_local() {
        assert_eq!(
            parse("file://localhost/home/u/x.pdf"),
            Ok(opening("/home/u/x.pdf", None))
        );
    }

    #[test]
    fn other_schemes_are_an_error() {
        for arg in [
            "sftp://host/x.pdf",
            "smb://server/share/x.pdf",
            "HTTPS://a/b.pdf",
        ] {
            let error = parse(arg).unwrap_err();
            assert!(error.contains("only local files"), "{arg}: {error}");
        }
    }

    #[test]
    fn things_that_only_look_like_schemes_are_paths() {
        for arg in [
            "C:\\x.pdf",
            "a:b.pdf",
            "1x://y.pdf",
            "a b://c.pdf",
            "://x.pdf",
        ] {
            assert_eq!(parse(arg), Ok(opening(arg, None)), "{arg}");
        }
    }

    #[test]
    fn a_link_with_a_query_is_an_error() {
        for arg in ["file:///a?b.pdf", "noido:///a?b.pdf#page=2"] {
            let error = parse(arg).unwrap_err();
            assert!(error.contains("%3F"), "{arg}: {error}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn other_host_is_an_error() {
        let error = parse("file://server/x.pdf").unwrap_err();
        assert!(error.contains("not a local file"), "{error}");
    }

    #[test]
    fn fragment_rules() {
        use Target::{Named, Page};
        let cases: [(&str, Option<Target>); 11] = [
            ("page=3", Some(Page(2))),
            ("nameddest=sec%202", Some(Named("sec 2".into()))),
            ("page=3&nameddest=a", Some(Named("a".into()))),
            ("nameddest=a#page=4", Some(Page(3))),
            ("zoom=200&page=2", Some(Page(1))),
            ("page=3&page=0", Some(Page(2))),
            ("page=0", None),
            ("page=x", None),
            ("", None),
            ("zoom=50", None),
            ("nameddest=", None),
        ];
        for (fragment, expected) in cases {
            assert_eq!(parse_fragment(fragment), expected, "{fragment}");
        }
    }

    /// Where a link to text goes: page 51, part 7, character 1234.
    fn in_text() -> Target {
        Target::Text {
            page: 50,
            at: Location {
                part: 7,
                char: 1234,
            },
        }
    }

    #[test]
    fn a_place_in_text_is_read_in_any_order() {
        use Target::{Named, Page};
        let text = |page, part, char| {
            Some(Target::Text {
                page,
                at: Location { part, char },
            })
        };
        for (fragment, expected) in [
            ("page=51&at=7.1234", text(50, 7, 1234)),
            ("at=7.1234&page=51", text(50, 7, 1234)),
            ("page=51&zoom=2&at=0.0", text(50, 0, 0)),
            ("page=51&at=7%2E1234", text(50, 7, 1234)),
            // Twice: the last that parses.
            ("page=2&at=1.2&at=3.4", text(1, 3, 4)),
            ("page=2&at=1.2&at=x", text(1, 1, 2)),
            ("page=2&at=1.2&page=5", text(4, 1, 2)),
            // A named place replaces the page, and what belongs to it.
            ("page=2&at=1.2&nameddest=a", Some(Named("a".into()))),
            ("nameddest=a&page=2&at=1.2", text(1, 1, 2)),
            // Without a page there is nothing to fall back on.
            ("at=7.1234", None),
            ("page=0&at=7.1234", None),
            ("page=51&at=18446744073709551615.18446744073709551615", {
                let huge = usize::try_from(u64::MAX).ok();
                huge.map_or(Some(Page(50)), |huge| text(50, huge, huge))
            }),
        ] {
            assert_eq!(parse_fragment(fragment), expected, "{fragment}");
        }
    }

    #[test]
    fn junk_for_a_place_in_text_leaves_the_page() {
        for at in [
            "",
            ".",
            "7",
            "7.",
            ".1234",
            "7.1234.5",
            "-7.1234",
            "7.-1234",
            "7,1234",
            "7. 1234",
            "x.y",
            "99999999999999999999999.0",
            "0.99999999999999999999999",
            "%FF.1",
        ] {
            let fragment = format!("page=51&at={at}");
            let read = parse_fragment(&fragment);
            assert_eq!(read, Some(Target::Page(50)), "{fragment}");
        }
    }

    /// How noido read a fragment before it knew `at`: noidos that do are
    /// still around, and must get the page.
    fn read_by_an_older_noido(fragment: &str) -> Option<Target> {
        fragment.rsplit(['&', '#']).find_map(|parameter| {
            let (name, value) = parameter.split_once('=')?;
            let value = percent_decode_str(value).decode_utf8_lossy();
            match name {
                "page" => match value.parse::<usize>() {
                    Ok(page @ 1..) => Some(Target::Page(page - 1)),
                    _ => None,
                },
                "nameddest" if !value.is_empty() => Some(Target::Named(value.into_owned())),
                _ => None,
            }
        })
    }

    #[test]
    fn an_older_noido_reads_a_place_in_text_as_its_page() {
        let written = to_fragment(&in_text());
        assert_eq!(written, "page=51&at=7.1234");
        for fragment in [&written, "at=7.1234&page=51"] {
            let read = read_by_an_older_noido(fragment);
            assert_eq!(read, Some(Target::Page(50)), "{fragment}");
        }
    }

    #[test]
    fn fragment_round_trip() {
        for target in [
            Target::Page(0),
            Target::Page(51),
            Target::Named("a b&c#d%=e".into()),
            Target::Named("Smörgås".into()),
            in_text(),
        ] {
            assert_eq!(parse_fragment(&to_fragment(&target)), Some(target.clone()));
        }
        assert_eq!(to_fragment(&Target::Page(51)), "page=52");
    }

    fn page_link(path: &Path, page: usize) -> Option<String> {
        place_link(path, &Target::Page(page))
    }

    #[cfg(unix)]
    #[test]
    fn page_link_form() {
        assert_eq!(
            page_link(Path::new("/home/u/books/Some Book.pdf"), 50).as_deref(),
            Some("noido:///home/u/books/Some%20Book.pdf#page=51")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_goes_to_a_named_place_too() {
        let path = "/b/Some Book.pdf";
        for target in [
            Target::Page(0),
            Target::Named("chapter (1)#%2".into()),
            in_text(),
        ] {
            let link = place_link(Path::new(path), &target).unwrap();
            assert!(!link.contains(['(', ')']), "{link}");
            assert_eq!(parse(&link), Ok(opening(path, Some(target))), "{link}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn parentheses_are_encoded() {
        let link = page_link(Path::new("/b/x (2).pdf"), 0).unwrap();
        assert!(link.contains("x%20%282%29.pdf"), "{link}");
        assert!(!link.contains(['(', ')']), "{link}");
    }

    #[cfg(unix)]
    #[test]
    fn copied_links_open_the_same_file() {
        for path in [
            "/b/a#b.pdf",
            "/b/100%.pdf",
            "/b/q?.pdf",
            "/b/(x).pdf",
            "/b/Smörgås ö.pdf",
            "/b/a&b=c.pdf",
            "/b/a%20b.pdf",
        ] {
            let link = page_link(Path::new(path), 4).unwrap();
            assert_eq!(
                parse(&link),
                Ok(opening(path, Some(Target::Page(4)))),
                "{path} → {link}"
            );
        }
    }

    #[test]
    fn relative_path_has_no_link() {
        assert_eq!(page_link(Path::new("x.pdf"), 0), None);
    }

    /// The label of a Markdown link, with its brackets.
    #[cfg(unix)]
    fn label(name: &str, target: &Target, heading: Option<&str>) -> String {
        let link = markdown_link(Path::new("/b/x"), name, target, heading).unwrap();
        link[..link.find("](").unwrap() + 1].to_owned()
    }

    #[cfg(unix)]
    #[test]
    fn markdown_form() {
        let book = Path::new("/b/Some Book.pdf");
        assert_eq!(
            markdown_link(book, "Some Book.pdf", &Target::Page(50), None).as_deref(),
            Some("[Some Book, p. 51](noido:///b/Some%20Book.pdf#page=51)")
        );
        let label = |name| label(name, &Target::Page(0), None);
        assert_eq!(label("Notes.PDF"), "[Notes, p. 1]");
        assert_eq!(label("a.pdf.zip"), "[a.pdf.zip, p. 1]");
        assert_eq!(label("x [draft] \\ y.pdf"), "[x \\[draft\\] \\\\ y, p. 1]");
    }

    #[cfg(unix)]
    #[test]
    fn a_markdown_link_to_text_has_the_heading_for_the_page() {
        let book = Path::new("/b/Some Book.epub");
        let link = |heading| markdown_link(book, "Some Book.epub", &in_text(), heading).unwrap();
        let to = "(noido:///b/Some%20Book.epub#page=51&at=7.1234)";
        assert_eq!(
            link(Some("Chapter 7")),
            format!("[Some Book, Chapter 7]{to}")
        );
        assert_eq!(link(None), format!("[Some Book]{to}"));
        assert_eq!(link(Some(" \n ")), format!("[Some Book]{to}"));
    }

    #[cfg(unix)]
    #[test]
    fn a_heading_is_fit_for_a_label() {
        let label = |heading: &str| label("B.md", &in_text(), Some(heading));
        assert_eq!(label("a [b] \\ c]"), "[B, a \\[b\\] \\\\ c\\]]");
        assert_eq!(
            label(" One\r\n\n two\t\u{7}three\u{a0} "),
            "[B, One two three]"
        );
        assert_eq!(label("`Vec<T>` in use"), "[B, \\`Vec\\<T>\\` in use]");
        let long = "å".repeat(80);
        assert_eq!(label(&long), format!("[B, {long}]"));
        assert_eq!(label(&format!("{long}å")), format!("[B, {long}…]"));
        // Cut before it is escaped, and without the space at the cut.
        let brackets = "[".repeat(81);
        assert_eq!(label(&brackets), format!("[B, {}…]", "\\[".repeat(80)));
        let spaced = format!("{} b", "a".repeat(79));
        assert_eq!(label(&spaced), format!("[B, {}…]", "a".repeat(79)));
    }

    /// What Markdown makes of the link `source`: its label, which has no
    /// styles, only the link's own.
    #[cfg(unix)]
    fn shown(source: &str) -> String {
        use noido_blocks::{BlockKind, Style, markdown};
        let tree = markdown::parse(source);
        let [block] = &tree.blocks[..] else {
            panic!("{source}: {tree:?}");
        };
        let BlockKind::Paragraph(text) = &block.kind else {
            panic!("{source}: {block:?}");
        };
        let link = |s: &Style| matches!(s, Style::Link { dest } if dest.starts_with("noido:"));
        assert!(text.styles.iter().all(|s| link(&s.style)), "{source}");
        assert_eq!(text.styles.len(), 1, "{source}");
        assert_eq!(text.styles[0].drawn, 0..text.string.len(), "{source}");
        text.string.clone()
    }

    #[cfg(unix)]
    #[test]
    fn a_label_reads_as_the_heading_in_markdown() {
        for heading in [
            "__init__",
            "The __init__ method",
            "_private and _other_",
            "snake_case and more_of_it",
            "a__b__c",
            "(_a_)",
            "*args, **kwargs",
            "2 * 3 * 4",
            "a*b*c",
            "***",
            "~/bin and ~/lib, ~~old~~, ~a~",
            "`Vec<T>` in <b>use</b>",
            "&amp; and &#38; and &nbsp;, AT&T; R&D",
            "a [b](c) ![d] \\ e\\",
        ] {
            let link = |name, heading| {
                markdown_link(Path::new("/b/x_y_*z*.md"), name, &in_text(), heading).unwrap()
            };
            let source = link("B.md", Some(heading));
            assert_eq!(shown(&source), format!("B, {heading}"), "{source}");
            assert_eq!(shown(&link(heading, None)), heading);
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_ordinary_label_has_no_backslashes() {
        for heading in [
            "Chapter 7: What next?",
            "snake_case and größe_2",
            "a & b; R&D at AT&T",
            "1. #hash (x) + y - z!",
        ] {
            let expected = format!("[B, {heading}]");
            assert_eq!(label("B.md", &in_text(), Some(heading)), expected);
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_endings_of_documents_are_left_out_of_the_name() {
        for (name, title) in [
            ("a.epub", "a"),
            ("a.EPUB", "a"),
            ("a.md", "a"),
            ("a.Markdown", "a"),
            ("a.txt", "a"),
            ("a.pdf.md", "a.pdf"),
            ("a.cbz", "a.cbz"),
            ("a.b", "a.b"),
            ("Vol. 2", "Vol. 2"),
            ("å", "å"),
            (".md", ".md"),
            ("two\nlines.md", "two lines"),
        ] {
            assert_eq!(label(name, &in_text(), None), format!("[{title}]"));
        }
    }
}
