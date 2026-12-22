//! Which local file an image in markdown names, if it names one.

use percent_encoding::percent_decode_str;
use url::Url;

/// The file an image's `src` names: an absolute path, or one from the
/// document's folder, the same for `a.png` and `./a.png`. `None` for an
/// image anywhere but in a file of this machine, or a name that is no
/// UTF-8.
pub(crate) fn local_path(src: &str) -> Option<String> {
    let path = match scheme(src) {
        Some(scheme) if scheme.eq_ignore_ascii_case("file") => {
            let url = Url::parse(src).ok()?;
            // On Windows, a host is a share on the network.
            if url.host().is_some() {
                return None;
            }
            url.to_file_path()
                .ok()?
                .into_os_string()
                .into_string()
                .ok()?
        }
        Some(_) => return None,
        None => {
            let path = src.split(['?', '#']).next().unwrap_or_default();
            percent_decode_str(path).decode_utf8().ok()?.into_owned()
        }
    };
    // Windows takes either slash.
    let path = path.replace('\\', "/");
    // `//host/...` is a web address, or on Windows a share on the network.
    if path.starts_with("//") {
        return None;
    }
    let path = plain(&path);
    (!path.is_empty()).then_some(path)
}

/// `path` without its `.` steps and doubled slashes, so that a file named
/// in two ways is one image. `..` stays: after a symbolic link it is not
/// the folder before it. So does a slash at the end, which no file has.
fn plain(path: &str) -> String {
    let mut plain = String::with_capacity(path.len());
    if path.starts_with('/') {
        plain.push('/');
    }
    let mut steps = path.split('/').peekable();
    while let Some(step) = steps.next() {
        if !matches!(step, "" | ".") {
            plain.push_str(step);
            if steps.peek().is_some() {
                plain.push('/');
            }
        }
    }
    plain
}

/// The scheme `src` starts with. A single letter is a Windows drive.
fn scheme(src: &str) -> Option<&str> {
    let (scheme, _) = src.split_once(':')?;
    let mut chars = scheme.chars();
    let is_scheme = scheme.len() > 1
        && chars.next()?.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    is_scheme.then_some(scheme)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(p: &str) -> Option<String> {
        Some(p.to_string())
    }

    #[test]
    fn a_path_is_itself() {
        assert_eq!(local_path("a.png"), path("a.png"));
        assert_eq!(local_path("../pics/my pic.png"), path("../pics/my pic.png"));
        assert_eq!(local_path("/pics/a.png"), path("/pics/a.png"));
    }

    #[test]
    fn one_file_has_one_path() {
        for src in [
            "x/a.png",
            "./x/a.png",
            "x/./a.png",
            "x//a.png",
            ".//x/.//a.png",
            r".\x\\a.png",
            "%2E/x/a.png",
        ] {
            assert_eq!(local_path(src), path("x/a.png"), "{src}");
        }
        // Absolute stays absolute, and no network share.
        for src in ["/x/a.png", "/./x/a.png", "/.//x//a.png", "/x/./a.png"] {
            assert_eq!(local_path(src), path("/x/a.png"), "{src}");
        }
        assert_eq!(local_path("C:/.//a.png"), path("C:/a.png"));
        // Not a file: the slash at the end says a folder.
        assert_eq!(local_path("a.png/"), path("a.png/"));
        assert_eq!(local_path("a.png/."), path("a.png/"));
        assert_eq!(local_path("."), None);
        assert_eq!(local_path("./"), None);
    }

    #[test]
    fn a_step_up_is_kept() {
        // `x` may be a symbolic link, and `x/..` another folder than `.`.
        assert_eq!(local_path("x/../a.png"), path("x/../a.png"));
        assert_eq!(local_path(".././a.png"), path("../a.png"));
        assert_eq!(local_path("/..//a.png"), path("/../a.png"));
        // Names that start with a dot are names.
        assert_eq!(local_path(".x/.a.png"), path(".x/.a.png"));
        assert_eq!(local_path("..."), path("..."));
    }

    #[test]
    fn a_path_is_percent_decoded() {
        assert_eq!(local_path("my%20pic%231.png"), path("my pic#1.png"));
        assert_eq!(local_path("f%C3%A5gel.png"), path("fågel.png"));
        // No escape: itself.
        assert_eq!(local_path("100%.png"), path("100%.png"));
        // Latin-1, not UTF-8.
        assert_eq!(local_path("f%E5gel.png"), None);
    }

    #[test]
    fn a_query_and_a_fragment_are_cut_off() {
        assert_eq!(local_path("a.png?raw=true"), path("a.png"));
        assert_eq!(local_path("a.png#gh-dark-mode-only"), path("a.png"));
        assert_eq!(local_path("a.png#x?y"), path("a.png"));
        assert_eq!(local_path("#a"), None);
        assert_eq!(local_path(""), None);
    }

    #[test]
    fn a_backslash_is_a_slash() {
        assert_eq!(local_path(r"pics\a.png"), path("pics/a.png"));
        assert_eq!(local_path(r"C:\pics\a.png"), path("C:/pics/a.png"));
    }

    #[test]
    fn a_remote_image_is_not_local() {
        for src in [
            "http://example.org/a.png",
            "HTTPS://example.org/a.png",
            "ftp://example.org/a.png",
            "data:image/png;base64,AAAA",
            "//example.org/a.png",
            "//./example.org/a.png",
            r"\\server\share\a.png",
            // A network share again, once decoded.
            "/%2Fserver/share/a.png",
            "%5C%5Cserver/share/a.png",
        ] {
            assert_eq!(local_path(src), None, "{src}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_file_url_names_a_file_of_this_machine() {
        let file = path("/pics/my pic.png");
        assert_eq!(local_path("file:///pics/my%20pic.png"), file);
        assert_eq!(local_path("file:/pics/my pic.png"), file);
        assert_eq!(local_path("FILE://localhost/pics/my%20pic.png?x#y"), file);
    }

    #[test]
    fn a_file_url_with_a_host_is_not_local() {
        assert_eq!(local_path("file://server/share/a.png"), None);
    }
}
