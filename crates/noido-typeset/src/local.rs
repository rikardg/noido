//! Which local file an image in markdown names, if it names one.

use std::ffi::OsStr;
use std::path::{Component, Path};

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

/// Whether looking for `path` from `folder` could have the automounter
/// contact a host, as `/net/<host>/...` does where its `-hosts` map is on.
/// Not for the host `folder` itself is on. By the names alone, with those
/// links to the root that every machine has: another symbolic link can get
/// round it.
pub(crate) fn contacts_a_host(folder: &Path, path: &str) -> bool {
    let path = folder.join(path);
    if !cfg!(unix) || !path.is_absolute() {
        return false;
    }
    let mut own = Vec::new();
    folder.components().for_each(|step| walk(&mut own, step));
    let own = automounted(&own);
    // Each folder on the way is looked in, wherever the path ends.
    let mut steps = Vec::new();
    path.components().any(|step| {
        walk(&mut steps, step);
        let host = automounted(&steps);
        host.is_some() && host != own
    })
}

/// Takes one more `step` of a path, from the folder that `steps` lead to.
fn walk<'a>(steps: &mut Vec<&'a OsStr>, step: Component<'a>) {
    match step {
        Component::Normal(name) => steps.push(name),
        Component::ParentDir => {
            steps.pop();
        }
        Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
    }
}

/// The host whose folder in `/net` the `steps` from the root lead to, or
/// into; or the folder of the system's links, which lead anywhere.
fn automounted<'a>(steps: &[&'a OsStr]) -> Option<&'a OsStr> {
    let macos = cfg!(target_os = "macos");
    let is = |step: &OsStr, name: &str| {
        // Its disks usually don't tell the case of a name.
        step == name || macos && step.eq_ignore_ascii_case(name)
    };
    let mut steps = steps;
    // As deep as links to the root are followed in one another.
    for _ in 0..8 {
        steps = match steps {
            [net, host, ..] if is(net, "net") => return Some(host),
            // Where macOS has what `/net` is a link to.
            [a, b, c, rest @ ..]
                if macos && is(a, "System") && is(b, "Volumes") && is(c, "Data") =>
            {
                rest
            }
            // One of them is a link to the root, by the name of its disk.
            [volumes, _, rest @ ..] if macos && is(volumes, "Volumes") => rest,
            // Folders by number, and a process's links to its root and others.
            [first, ..] if macos && is(first, ".vol") => return Some(first),
            [first, ..] if cfg!(target_os = "linux") && is(first, "proc") => return Some(first),
            _ => return None,
        };
    }
    steps.first().copied()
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

    #[cfg(unix)]
    #[test]
    fn a_path_under_net_contacts_a_host() {
        let from = |folder: &str, path: &str| contacts_a_host(Path::new(folder), path);
        for path in [
            "/net/host/a.png",
            "/net/host",
            "/x/../net/host/a.png",
            "/../net/host/a.png",
            "../../net/host/a.png",
            "../../../../net/host/x/a.png",
            // Contacted on the way, wherever the path ends.
            "/net/host/../../home/notes/a.png",
            "/net/x/../host/a.png",
        ] {
            assert!(from("/home/notes", path), "{path}");
        }
        for path in [
            "a.png",
            "net/host/a.png",
            "../net/host/a.png",
            "/network/host/a.png",
            "/x/net/host/a.png",
            "/net/../home/a.png",
        ] {
            assert!(!from("/home/notes", path), "{path}");
        }
        // A folder that isn't known in full says nothing of the root.
        assert!(!from("", "net/host/a.png"));
    }

    #[cfg(unix)]
    #[test]
    fn a_document_on_a_host_finds_its_images_there() {
        let from = |path: &str| contacts_a_host(Path::new("/net/host/notes"), path);
        for path in ["a.png", "../pics/a.png", "/net/host/a.png", "/pics/a.png"] {
            assert!(!from(path), "{path}");
        }
        for path in ["../../other/a.png", "/net/other/a.png"] {
            assert!(from(path), "{path}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn net_has_other_names_on_macos() {
        for path in [
            "/NET/host/a.png",
            "/System/Volumes/Data/net/host/a.png",
            // Links to the root, for the disk the system is on.
            "/Volumes/Macintosh HD/net/host/a.png",
            "/volumes/x/System/Volumes/Data/net/host/a.png",
            "/Volumes/x/Volumes/x/net/host/a.png",
            "/.vol/16777220/2/net/host/a.png",
        ] {
            assert!(contacts_a_host(Path::new("/home/notes"), path), "{path}");
        }
        // Nested without end: more than is followed is not looked for.
        let nested = "/Volumes/x".repeat(100_000) + "/a.png";
        assert!(contacts_a_host(Path::new("/home/notes"), &nested));
        // A disk of its own, with no `net` at its top.
        for path in ["/Volumes/x/a.png", "/Volumes/x/pics/net/a/b.png"] {
            assert!(!contacts_a_host(Path::new("/home/notes"), path), "{path}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_has_links_to_net_on_linux() {
        for path in [
            "/proc/self/root/net/host/a.png",
            "/proc/1/cwd/net/host/a.png",
            "/proc/self/root/../../net/host/a.png",
            "/proc/thread-self/root/net/host/a.png",
        ] {
            assert!(contacts_a_host(Path::new("/home/notes"), path), "{path}");
        }
        assert!(!contacts_a_host(Path::new("/home/notes"), "/process/a.png"));
    }
}
