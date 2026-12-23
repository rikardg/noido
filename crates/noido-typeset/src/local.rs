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

/// Whether looking for `path` from `folder` could have the system contact a
/// host, as `/net/<host>/...` does where the automounter's `-hosts` map is
/// on; see [`automounted`]. Not for the host `folder` itself is on. By the
/// names alone, with those links to the root that every machine has:
/// another symbolic link can get round it.
pub fn contacts_a_host(folder: &Path, path: &str) -> bool {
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

/// The host whose folder the `steps` from the root lead to, or into, with
/// the folder that has it; or the folder of the system's links, which lead
/// anywhere.
///
/// `/net` has hosts, and `/afs` the cells of AFS, found by name in the DNS.
/// `/home` and `/Network/Servers` are the automounter's on macOS alone:
/// elsewhere `/home` has the home folders themselves.
fn automounted<'a>(steps: &[&'a OsStr]) -> Option<(&'static str, &'a OsStr)> {
    let macos = cfg!(target_os = "macos");
    let mut steps = steps;
    // As deep as links to the root are followed in one another.
    for _ in 0..8 {
        steps = match steps {
            [net, host, ..] if is(net, "net") => return Some(("net", host)),
            // A cell has a second name, with a dot before it.
            [afs, cell, ..] if is(afs, "afs") => {
                let plain = cell.to_str().and_then(|cell| cell.strip_prefix('.'));
                return Some(("afs", plain.map_or(*cell, OsStr::new)));
            }
            [home, user, ..] if macos && is(home, "home") => return Some(("home", user)),
            [network, servers, host, ..]
                if macos && is(network, "Network") && is(servers, "Servers") =>
            {
                return Some(("Servers", host));
            }
            // Where macOS has what `/net` is a link to.
            [a, b, c, rest @ ..]
                if macos && is(a, "System") && is(b, "Volumes") && is(c, "Data") =>
            {
                rest
            }
            // One of them is a link to the root, by the name of its disk.
            [volumes, _, rest @ ..] if macos && is(volumes, "Volumes") => rest,
            // Folders by number, and any path once more, with flags.
            [first, ..]
                if macos
                    && [".vol", ".nofollow", ".resolve"]
                        .iter()
                        .any(|n| is(first, n)) =>
            {
                return Some(("", first));
            }
            // A process's links to its root and others.
            [first, ..] if cfg!(target_os = "linux") && is(first, "proc") => {
                return Some(("", first));
            }
            _ => return None,
        };
    }
    steps.first().map(|first| ("", *first))
}

/// Whether the system takes `step` for `name`, which is ASCII. The disks of
/// macOS usually don't tell the case of a name, nor `ſ` from `s` or
/// `ﬆ` from `st`: they fold it in full, as Unicode has it. (No letter
/// with a mark is ASCII when taken apart, so normalising adds nothing but
/// the Kelvin sign, which is folded to `k` too.)
fn is(step: &OsStr, name: &str) -> bool {
    if step == name {
        return true;
    }
    // No letter that is folded to ASCII has more than three bytes; a long
    // name is not gone through again for each step after it.
    if !cfg!(target_os = "macos") || step.len() > 3 * name.len() {
        return false;
    }
    // To lower case for the Kelvin sign, then to upper case for the others.
    let folded = |s: &str| -> String { s.to_lowercase().to_uppercase() };
    step.to_str()
        .is_some_and(|step| folded(step) == folded(name))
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
            "/net/host/../../books/notes/a.png",
            "/net/x/../host/a.png",
            // The cells of AFS are found by their names in the DNS.
            "/afs/example.org/a.png",
            "../../afs/example.org/a.png",
        ] {
            assert!(from("/books/notes", path), "{path}");
        }
        for path in [
            "a.png",
            "net/host/a.png",
            "../net/host/a.png",
            "/network/host/a.png",
            "/x/net/host/a.png",
            "/net/../pics/a.png",
            "/afsx/example.org/a.png",
            "/pics/afs/example.org/a.png",
        ] {
            assert!(!from("/books/notes", path), "{path}");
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
        for path in ["../../other/a.png", "/net/other/a.png", "/afs/host/a.png"] {
            assert!(from(path), "{path}");
        }
        // The two names of one cell: as it is, and to write to.
        let from = |path: &str| contacts_a_host(Path::new("/afs/example.org/notes"), path);
        assert!(!from("/afs/example.org/a.png"));
        assert!(!from("/afs/.example.org/a.png"));
        assert!(from("/afs/example.com/a.png"));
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
            "/.nofollow/System/Volumes/Data/net/host/a.png",
            "/.resolve/1/System/Volumes/Data/net/host/a.png",
            "/Volumes/x/.nofollow/net/host/a.png",
            // One name to the file system: its case is folded as Unicode has it.
            "/Sy\u{17f}tem/Volumes/Data/net/host/a.png",
            "/Sy\u{fb06}em/Volumes/Data/net/host/a.png",
            "/SY\u{fb05}EM/Volume\u{17f}/Data/net/host/a.png",
            "/Volume\u{17f}/Macintosh HD/net/host/a.png",
        ] {
            assert!(contacts_a_host(Path::new("/books/notes"), path), "{path}");
        }
        // Nested without end: more than is followed is not looked for.
        let nested = "/Volumes/x".repeat(100_000) + "/a.png";
        assert!(contacts_a_host(Path::new("/books/notes"), &nested));
        // A disk of its own, with no `net` at its top.
        for path in ["/Volumes/x/a.png", "/Volumes/x/pics/net/a/b.png"] {
            assert!(!contacts_a_host(Path::new("/books/notes"), path), "{path}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_has_more_automounts_than_net() {
        let from = |folder: &str, path: &str| contacts_a_host(Path::new(folder), path);
        for path in [
            "/home/somebody/a.png",
            "/HOME/somebody/a.png",
            "/System/Volumes/Data/home/somebody/a.png",
            "/Network/Servers/host/a.png",
            "/Networ\u{212a}/\u{17f}ervers/host/a.png",
            "/AF\u{17f}/example.org/a.png",
        ] {
            assert!(from("/Users/notes", path), "{path}");
            // One name in two of them is not one host.
            assert!(from("/net/host", path), "{path}");
            assert!(from("/net/somebody", path), "{path}");
        }
        for path in [
            "/Users/home/x/a.png",
            "/Network/Library/x/a.png",
            "/homes/x/a.png",
        ] {
            assert!(!from("/Users/notes", path), "{path}");
        }
        let home = "/System/Volumes/Data/home/me/notes";
        assert!(!from(home, "../a.png"));
        assert!(!from(home, "/home/me/a.png"));
        assert!(from(home, "/home/you/a.png"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_home_folder_is_a_folder_on_linux() {
        for path in [
            "/home/me/a.png",
            "/home/you/a.png",
            "/Network/Servers/host/a.png",
            "/.nofollow/x/a.png",
            "/.resolve/1/a.png",
            "/NET/host/a.png",
            "/af\u{17f}/example.org/a.png",
        ] {
            assert!(
                !contacts_a_host(Path::new("/home/me/notes"), path),
                "{path}"
            );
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
            assert!(contacts_a_host(Path::new("/books/notes"), path), "{path}");
        }
        assert!(!contacts_a_host(
            Path::new("/books/notes"),
            "/process/a.png"
        ));
    }
}
