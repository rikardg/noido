use std::io::{Cursor, Write};

use noido_epub::{EpubError, PartKind, TocEntry, image_data, image_size, is_epub, open};
use noido_image::test_util::jpeg_claiming;
use zip::write::SimpleFileOptions;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn kind(k: &PartKind) -> &'static str {
    match k {
        PartKind::Text(_) => "Text",
        PartKind::Cover { .. } => "Cover",
        PartKind::Image => "Image",
        PartKind::Unreadable => "Unreadable",
    }
}

fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
    let files: Vec<_> = files.iter().map(|(n, d)| (*n, d.as_bytes())).collect();
    zip_of_bytes(&files)
}

fn zip_of_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        w.start_file(*name, SimpleFileOptions::default()).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap().into_inner()
}

const CONTAINER: &str = r#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="p.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;

#[test]
fn book_has_its_metadata() {
    let book = open(&fixture("book.epub"), 8 << 20).ok().unwrap();
    assert_eq!(book.meta.title.as_deref(), Some("A Small Book"));
    assert_eq!(book.meta.creators, ["Ann Author", "Bo Writer"]);
    assert_eq!(book.meta.language.as_deref(), Some("sv"));
    assert_eq!(book.meta.subject.as_deref(), Some("Tests"));
}

#[test]
fn book_parts_follow_the_spine() {
    let book = open(&fixture("book.epub"), 8 << 20).ok().unwrap();
    let paths: Vec<&str> = book.parts.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "OEBPS/cover.xhtml",
            "OEBPS/text/ch1.xhtml",
            "OEBPS/text/ch 2.xhtml"
        ]
    );
    let kinds: Vec<&str> = book.parts.iter().map(|p| kind(&p.kind)).collect();
    assert_eq!(kinds, ["Cover", "Text", "Text"]);
}

#[test]
fn book2_keeps_spine_places_whatever_happens() {
    let book = open(&fixture("book2.epub"), 8 << 20).ok().unwrap();
    assert_eq!(book.meta.title.as_deref(), Some("Second Book"));
    assert_eq!(book.meta.language, None);
    let kinds: Vec<&str> = book.parts.iter().map(|p| kind(&p.kind)).collect();
    assert_eq!(
        kinds,
        ["Text", "Text", "Unreadable", "Unreadable", "Unreadable"]
    );
    assert_eq!(book.parts[1].path, "notes.html");
    assert_eq!(book.parts[2].path, "");
}

#[test]
fn drm_is_refused() {
    let err = open(&fixture("drm.epub"), 8 << 20).err().unwrap();
    assert_eq!(err, EpubError::Drm);
    assert_eq!(err.to_string(), "this EPUB is DRM-protected");
}

#[test]
fn drm_is_refused_when_the_encryption_file_is_slightly_malformed() {
    let opf = opf_with(false, false);
    let with = |encryption: &str| {
        let bytes = zip_of(&[
            ("META-INF/container.xml", CONTAINER),
            ("META-INF/encryption.xml", encryption),
            ("p.opf", &opf),
            ("a.xhtml", A),
        ]);
        open(&bytes, 8 << 20).err()
    };
    // `enc` undeclared, and a bare `&`.
    let encryption = |path: &str| {
        format!(
            r#"<encryption><enc:EncryptedData><KeyName>Tom & Jerry</KeyName><enc:CipherData><enc:CipherReference URI="{path}"/></enc:CipherData></enc:EncryptedData></encryption>"#
        )
    };
    assert_eq!(with(&encryption("a.xhtml")), Some(EpubError::Drm));
    // A font's is no DRM, however it is written.
    assert_eq!(with(&encryption("font.otf")), None);
}

#[test]
fn obfuscated_fonts_open() {
    assert!(open(&fixture("obfuscated.epub"), 8 << 20).is_ok());
}

#[test]
fn too_large_counts_the_spine_xhtml() {
    let bytes = fixture("book.epub");
    let mut zip = zip::ZipArchive::new(Cursor::new(&bytes[..])).unwrap();
    let n: usize = [
        "OEBPS/cover.xhtml",
        "OEBPS/text/ch1.xhtml",
        "OEBPS/text/ch 2.xhtml",
    ]
    .iter()
    .map(|name| zip.by_name(name).unwrap().size() as usize)
    .sum();
    assert_eq!(open(&bytes, 100).err(), Some(EpubError::TooLarge(n)));
    assert!(open(&bytes, n).is_ok());
}

/// `bytes` with the uncompressed size of `name` rewritten to `size`, in
/// its local header and in the central directory.
fn with_declared_size(mut bytes: Vec<u8>, name: &str, size: u32) -> Vec<u8> {
    let sizes: Vec<usize> = bytes
        .windows(4)
        .enumerate()
        .filter_map(|(at, signature)| match signature {
            b"PK\x03\x04" => Some((at + 22, at + 30)),
            b"PK\x01\x02" => Some((at + 24, at + 46)),
            _ => None,
        })
        .filter(|&(_, name_at)| bytes.get(name_at..name_at + name.len()) == Some(name.as_bytes()))
        .map(|(size_at, _)| size_at)
        .collect();
    assert_eq!(sizes.len(), 2);
    for size_at in sizes {
        bytes[size_at..size_at + 4].copy_from_slice(&size.to_le_bytes());
    }
    bytes
}

#[test]
fn a_chapter_larger_than_its_header_says_is_not_read() {
    let big = format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><p>{}</p></body></html>"#,
        "x".repeat(500)
    );
    let honest = zip_of(&[
        ("META-INF/container.xml", CONTAINER),
        ("p.opf", OPF_PLAIN),
        ("a.xhtml", &big),
    ]);
    let lying = with_declared_size(honest, "a.xhtml", 10);
    let mut zip = zip::ZipArchive::new(Cursor::new(&lying[..])).unwrap();
    assert_eq!(zip.by_name("a.xhtml").unwrap().size(), 10);
    // The declared 10 bytes pass the first check. The zip reader stops at
    // the declared size with an error, before the cap of what is left of
    // the limit, so the chapter is unreadable and nothing past it inflates.
    // This pins the zip crate's own guard: a canary for a zip upgrade that
    // drops it and leaves only the cap.
    for limit in [100, 8 << 20] {
        let book = open(&lying, limit).ok().unwrap();
        assert_eq!(kind(&book.parts[0].kind), "Unreadable", "{limit}");
    }
}

#[test]
fn no_limit_at_all_opens() {
    let bytes = zip_of(&[
        ("META-INF/container.xml", CONTAINER),
        ("p.opf", OPF_PLAIN),
        ("a.xhtml", A),
    ]);
    assert!(open(&bytes, usize::MAX).is_ok());
}

#[test]
fn not_an_epub() {
    let comic = fixture("comic.cbz");
    assert!(!is_epub(&comic));
    assert_eq!(open(&comic, 8 << 20).err(), Some(EpubError::NoContainer));
    assert_eq!(open(b"hello", 8 << 20).err(), Some(EpubError::NotZip));
    assert!(!is_epub(b"hello"));
    for name in ["book.epub", "book2.epub", "drm.epub", "obfuscated.epub"] {
        assert!(is_epub(&fixture(name)), "{name}");
    }
}

#[test]
fn an_empty_spine_is_refused() {
    let opf =
        r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest/><spine/></package>"#;
    let bytes = zip_of(&[("META-INF/container.xml", CONTAINER), ("p.opf", opf)]);
    let err = open(&bytes, 8 << 20).err().unwrap();
    assert_eq!(err, EpubError::EmptySpine);
    assert_eq!(err.to_string(), "not a readable EPUB: the spine is empty");
}

#[test]
fn a_container_without_package_is_refused() {
    let bytes = zip_of(&[("META-INF/container.xml", CONTAINER)]);
    let err = open(&bytes, 8 << 20).err().unwrap();
    assert_eq!(err, EpubError::NoPackage);
    assert_eq!(err.to_string(), "not a readable EPUB: no package");
}

#[test]
fn only_the_first_spine_item_can_be_a_cover() {
    let opf = r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest>
        <item id="a" href="a.png" media-type="image/png"/>
        <item id="b" href="b.png" media-type="image/png"/>
        <item id="c" href="c.xhtml" media-type="application/xhtml+xml"/>
        <item id="d" href="d.xhtml" media-type="application/xhtml+xml"/>
        </manifest><spine><itemref idref="a"/><itemref idref="b"/><itemref idref="c"/><itemref idref="d"/></spine>
        <guide><reference type="cover" href="c.xhtml"/></guide></package>"#;
    let xhtml = |body: &str| {
        format!(r#"<html xmlns="http://www.w3.org/1999/xhtml"><body>{body}</body></html>"#)
    };
    let c = xhtml("<img src=\"a.png\"/>");
    let d = xhtml("<p>Text</p>");
    let bytes = zip_of(&[
        ("META-INF/container.xml", CONTAINER),
        ("p.opf", opf),
        ("c.xhtml", &c),
        ("d.xhtml", &d),
    ]);
    let book = open(&bytes, 8 << 20).ok().unwrap();
    let kinds: Vec<&str> = book.parts.iter().map(|p| kind(&p.kind)).collect();
    assert_eq!(kinds, ["Cover", "Image", "Text", "Text"]);
}

#[test]
fn a_guide_cover_without_characters_is_a_cover_and_with_characters_is_text() {
    let make = |first_body: &str| {
        let opf = r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest>
            <item id="c" href="c.xhtml" media-type="application/xhtml+xml"/>
            </manifest><spine><itemref idref="c"/></spine>
            <guide><reference type="cover" href="c.xhtml"/></guide></package>"#;
        let c = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><body>{first_body}</body></html>"#
        );
        let bytes = zip_of(&[
            ("META-INF/container.xml", CONTAINER),
            ("p.opf", opf),
            ("c.xhtml", &c),
        ]);
        let book = open(&bytes, 8 << 20).ok().unwrap();
        kind(&book.parts[0].kind)
    };
    assert_eq!(make("<div/>"), "Cover");
    assert_eq!(make("<p>Title</p>"), "Text");
}

/// The kind of a book's first part, whose file is `first_body` in an
/// indented real-looking file.
fn first_part(first_body: &str, marked: bool) -> &'static str {
    let guide = if marked {
        r#"<guide><reference type="cover" href="c.xhtml"/></guide>"#
    } else {
        ""
    };
    let opf = format!(
        r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest>
        <item id="c" href="c.xhtml" media-type="application/xhtml+xml"/>
        </manifest><spine><itemref idref="c"/></spine>{guide}</package>"#
    );
    let c = format!(
        "<?xml version=\"1.0\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:xlink=\"http://www.w3.org/1999/xlink\">\n  <head>\n    <title>Cover</title>\n  </head>\n  <body>\n{first_body}\n  </body>\n</html>\n"
    );
    let bytes = zip_of(&[
        ("META-INF/container.xml", CONTAINER),
        ("p.opf", &opf),
        ("c.xhtml", &c),
    ]);
    kind(&open(&bytes, 8 << 20).ok().unwrap().parts[0].kind)
}

#[test]
fn an_indented_image_cover_is_a_cover() {
    assert_eq!(
        first_part(
            "    <div>\n      <img src=\"cover.jpg\" alt=\"\"/>\n    </div>",
            false
        ),
        "Cover"
    );
}

#[test]
fn an_indented_svg_cover_is_a_cover() {
    let svg = "    <div>\n      <svg xmlns=\"http://www.w3.org/2000/svg\" version=\"1.1\" viewBox=\"0 0 600 800\">\n        <image width=\"600\" height=\"800\" xlink:href=\"cover.jpg\"/>\n      </svg>\n    </div>";
    assert_eq!(first_part(svg, false), "Cover");
    assert_eq!(first_part(svg, true), "Cover");
}

#[test]
fn an_svg_cover_with_a_title_is_a_cover() {
    let svg = "    <div>\n      <svg xmlns=\"http://www.w3.org/2000/svg\" version=\"1.1\" viewBox=\"0 0 600 800\">\n        <title>Cover</title>\n        <image width=\"600\" height=\"800\" xlink:href=\"cover.jpg\"/>\n      </svg>\n    </div>";
    assert_eq!(first_part(svg, false), "Cover");
    assert_eq!(first_part(svg, true), "Cover");
}

#[test]
fn a_cover_file_with_text_stays_text() {
    assert_eq!(
        first_part(
            "    <h1>Title</h1>\n    <img src=\"cover.jpg\" alt=\"\"/>",
            true
        ),
        "Text"
    );
    assert_eq!(first_part("    <h1>Title</h1>", false), "Text");
}

#[test]
fn a_file_with_no_text_and_no_image_is_cover_only_when_marked() {
    assert_eq!(first_part("    <div>\n    </div>", false), "Text");
    assert_eq!(first_part("    <div>\n    </div>", true), "Cover");
}

fn outline(entries: &[TocEntry]) -> String {
    let parts: Vec<String> = entries
        .iter()
        .map(|e| {
            let mut s = format!("{} -> {}", e.title, e.href);
            if !e.children.is_empty() {
                s += &format!(" [{}]", outline(&e.children));
            }
            s
        })
        .collect();
    parts.join(", ")
}

#[test]
fn book_toc_comes_from_the_nav() {
    let book = open(&fixture("book.epub"), 8 << 20).ok().unwrap();
    assert_eq!(
        outline(&book.toc),
        "Chapter One -> OEBPS/text/ch1.xhtml, \
         Chapter Two -> OEBPS/text/ch 2.xhtml#top [Later -> OEBPS/text/ch 2.xhtml#later], \
         Missing -> OEBPS/nowhere.xhtml"
    );
}

#[test]
fn book2_toc_comes_from_the_ncx() {
    let book = open(&fixture("book2.epub"), 8 << 20).ok().unwrap();
    assert_eq!(
        outline(&book.toc),
        "One -> one.html [Notes -> notes.html#n1]"
    );
}

const OPF_PLAIN: &str = r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#;
const A: &str = r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><p>x</p></body></html>"#;

#[test]
fn no_toc_is_an_empty_outline() {
    let bytes = zip_of(&[
        ("META-INF/container.xml", CONTAINER),
        ("p.opf", OPF_PLAIN),
        ("a.xhtml", A),
    ]);
    assert!(open(&bytes, 8 << 20).ok().unwrap().toc.is_empty());
}

#[test]
fn a_span_heading_is_kept_with_an_empty_href() {
    let opf = r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/><item id="n" href="d/nav.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest><spine><itemref idref="a"/></spine></package>"#;
    let nav = r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="landmarks"><ol><li><a href="x.xhtml">Skip</a></li></ol></nav><nav epub:type="toc"><ol><li><span>Part I</span><ol><li><a href="../a.xhtml#s">A</a></li></ol></li></ol></nav></body></html>"#;
    let bytes = zip_of(&[
        ("META-INF/container.xml", CONTAINER),
        ("p.opf", opf),
        ("a.xhtml", A),
        ("d/nav.xhtml", nav),
    ]);
    let book = open(&bytes, 8 << 20).ok().unwrap();
    assert_eq!(outline(&book.toc), "Part I ->  [A -> a.xhtml#s]");
}

#[test]
fn a_malformed_nav_gives_an_empty_toc() {
    let opf = r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/><item id="n" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest><spine><itemref idref="a"/></spine></package>"#;
    let bytes = zip_of(&[
        ("META-INF/container.xml", CONTAINER),
        ("p.opf", opf),
        ("a.xhtml", A),
        ("nav.xhtml", "<nav><ol><li>"),
    ]);
    assert!(open(&bytes, 8 << 20).ok().unwrap().toc.is_empty());
}

#[test]
fn toc_titles_are_trimmed_and_collapsed() {
    let book = open(&fixture("book.epub"), 8 << 20).ok().unwrap();
    assert_eq!(book.toc[1].title, "Chapter Two");
    let raw = fixture("book.epub");
    let mut zip = zip::ZipArchive::new(Cursor::new(raw)).unwrap();
    let mut nav = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("OEBPS/nav.xhtml").unwrap(), &mut nav).unwrap();
    assert!(nav.contains(">\n  Chapter\n  Two <"), "{nav}");
}

#[test]
fn an_href_resolves_against_the_file_it_is_in() {
    use noido_epub::resolve;
    let base = "OEBPS/text/ch 2.xhtml";
    assert_eq!(resolve(base, "ch1.xhtml"), "OEBPS/text/ch1.xhtml");
    assert_eq!(
        resolve(base, "ch%201.xhtml#a%20b"),
        "OEBPS/text/ch 1.xhtml#a b"
    );
    assert_eq!(resolve(base, "../cover.png"), "OEBPS/cover.png");
    assert_eq!(resolve(base, "#top"), "OEBPS/text/ch 2.xhtml#top");
    assert_eq!(resolve("a.xhtml", "b.xhtml#x"), "b.xhtml#x");
}

#[test]
fn a_fragment_is_percent_decoded_like_the_path() {
    use noido_epub::resolve;
    assert_eq!(resolve("t/a.xhtml", "#%C3%A5r"), "t/a.xhtml#år");
    assert_eq!(
        resolve("t/a.xhtml", "b%C3%A5.xhtml#%C3%A5r"),
        "t/bå.xhtml#år"
    );
    // Not an escape: kept as written.
    assert_eq!(resolve("a.xhtml", "#50%"), "a.xhtml#50%");
}

const NAV_DOCTYPE: &str = "<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\">\n<body>\n<nav epub:type=\"toc\">\n<ol>\n<li><a href=\"a.xhtml\">Chapter&nbsp;One&mdash;Start</a></li>\n</ol>\n</nav>\n</body>\n</html>\n";

const NCX_DOCTYPE: &str = "<?xml version=\"1.0\"?>\n<!DOCTYPE ncx PUBLIC \"-//NISO//DTD ncx 2005-1//EN\" \"http://www.daisy.org/z3986/2005/ncx-2005-1.dtd\">\n<ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\"><navMap><navPoint id=\"p\"><navLabel><text>From NCX</text></navLabel><content src=\"a.xhtml\"/></navPoint></navMap></ncx>";

fn opf_with(nav: bool, ncx: bool) -> String {
    let mut items =
        String::from(r#"<item id="a" href="a.xhtml" media-type="application/xhtml+xml"/>"#);
    if nav {
        items += r#"<item id="n" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#;
    }
    if ncx {
        items += r#"<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>"#;
    }
    let toc = if ncx { r#" toc="ncx""# } else { "" };
    format!(
        r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest>{items}</manifest><spine{toc}><itemref idref="a"/></spine></package>"#
    )
}

#[test]
fn a_nav_with_a_doctype_and_html_entities_gives_its_toc() {
    let opf = opf_with(true, false);
    let bytes = zip_of(&[
        ("META-INF/container.xml", CONTAINER),
        ("p.opf", &opf),
        ("a.xhtml", A),
        ("nav.xhtml", NAV_DOCTYPE),
    ]);
    let book = open(&bytes, 8 << 20).ok().unwrap();
    assert_eq!(outline(&book.toc), "Chapter One\u{2014}Start -> a.xhtml");
}

#[test]
fn a_ncx_with_a_doctype_gives_its_toc() {
    let opf = opf_with(false, true);
    let bytes = zip_of(&[
        ("META-INF/container.xml", CONTAINER),
        ("p.opf", &opf),
        ("a.xhtml", A),
        ("toc.ncx", NCX_DOCTYPE),
    ]);
    let book = open(&bytes, 8 << 20).ok().unwrap();
    assert_eq!(outline(&book.toc), "From NCX -> a.xhtml");
}

#[test]
fn the_ncx_is_the_fallback_when_the_nav_has_no_entries() {
    let opf = opf_with(true, true);
    // A nav document whose only nav lists landmarks has no table of
    // contents either.
    let landmarks = "<html xmlns:epub=\"http://www.idpf.org/2007/ops\"><body>\
                     <nav epub:type=\"landmarks\"><ol><li><a href=\"a.xhtml\">Start</a>\
                     </li></ol></nav></body></html>";
    for nav in [
        Some("<nav><ol><li>"),
        Some("<html><body/></html>"),
        Some(landmarks),
        None,
    ] {
        let mut files = vec![
            ("META-INF/container.xml", CONTAINER),
            ("p.opf", opf.as_str()),
            ("a.xhtml", A),
            ("toc.ncx", NCX_DOCTYPE),
        ];
        if let Some(nav) = nav {
            files.push(("nav.xhtml", nav));
        }
        let book = open(&zip_of(&files), 8 << 20).ok().unwrap();
        assert_eq!(outline(&book.toc), "From NCX -> a.xhtml", "{nav:?}");
    }
}

#[test]
fn a_package_and_container_with_a_doctype_open() {
    let opf = format!(
        "<?xml version=\"1.0\"?>\n<!DOCTYPE package PUBLIC \"+//ISBN 0-9673008-1-9//DTD OEB 1.2 Package//EN\" \"http://openebook.org/dtds/oeb-1.2/oebpk12.dtd\">\n{}",
        opf_with(false, false)
    );
    let container = format!(
        "<?xml version=\"1.0\"?>\n<!DOCTYPE container SYSTEM \"container.dtd\">\n{CONTAINER}"
    );
    let bytes = zip_of(&[
        ("META-INF/container.xml", &container),
        ("p.opf", &opf),
        ("a.xhtml", A),
    ]);
    assert_eq!(open(&bytes, 8 << 20).ok().unwrap().parts.len(), 1);
}

fn cover_of(book: &noido_epub::Epub) -> Vec<String> {
    match &book.parts[0].kind {
        PartKind::Cover { images } => images.clone(),
        _ => panic!("not a cover"),
    }
}

#[test]
fn the_cover_names_its_image() {
    let book = open(&fixture("book.epub"), 8 << 20).ok().unwrap();
    assert_eq!(cover_of(&book), ["OEBPS/cover.png"]);
}

/// A marked cover whose file holds no image; `manifest_extra` and
/// `metadata` may still name one.
fn marked_cover(manifest_extra: &str, metadata: &str) -> Vec<String> {
    let opf = format!(
        r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata>{metadata}</metadata><manifest>
        <item id="c" href="t/c.xhtml" media-type="application/xhtml+xml"/>{manifest_extra}
        </manifest><spine><itemref idref="c"/></spine>
        <guide><reference type="cover" href="t/c.xhtml"/></guide></package>"#
    );
    let c = r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><div/></body></html>"#;
    let bytes = zip_of(&[
        ("META-INF/container.xml", CONTAINER),
        ("p.opf", &opf),
        ("t/c.xhtml", c),
    ]);
    cover_of(&open(&bytes, 8 << 20).ok().unwrap())
}

#[test]
fn a_cover_with_no_image_names_none() {
    assert!(marked_cover("", "").is_empty());
}

#[test]
fn a_cover_with_no_image_falls_back_to_the_manifest() {
    let property =
        r#"<item id="i" href="art/c.png" media-type="image/png" properties="cover-image"/>"#;
    assert_eq!(marked_cover(property, ""), ["art/c.png"]);
    let plain = r#"<item id="i" href="art/m.png" media-type="image/png"/>"#;
    let meta = r#"<meta name="cover" content="i"/>"#;
    assert_eq!(marked_cover(plain, meta), ["art/m.png"]);
}

#[test]
fn an_image_in_the_spine_is_an_image_part() {
    let book = open(&fixture("images.epub"), 8 << 20).ok().unwrap();
    assert_eq!(kind(&book.parts[1].kind), "Image");
    assert_eq!(book.parts[1].path, "OEBPS/img/plate.png");
}

#[test]
fn image_size_reads_only_the_header() {
    let bytes = fixture("images.epub");
    assert_eq!(image_size(&bytes, "OEBPS/img/wide.png"), Some((800, 100)));
    assert_eq!(image_size(&bytes, "OEBPS/img/huge.png"), None);
    assert_eq!(image_size(&bytes, "OEBPS/img/broken.png"), None);
    assert_eq!(image_size(&bytes, "OEBPS/img/missing.png"), None);
}

#[test]
fn a_jpeg_has_a_size_up_to_the_limit_for_jpegs() {
    let bytes = zip_of_bytes(&[
        ("wide.jpg", &jpeg_claiming(8000, 6000, None)),
        ("turned.jpg", &jpeg_claiming(8000, 6000, Some(6))),
        ("over.jpg", &jpeg_claiming(12_000, 12_000, None)),
    ]);
    assert_eq!(image_size(&bytes, "wide.jpg"), Some((8000, 6000)));
    assert_eq!(image_size(&bytes, "turned.jpg"), Some((6000, 8000)));
    assert_eq!(image_size(&bytes, "over.jpg"), None);
}

#[test]
fn image_data_reads_the_entry() {
    let bytes = fixture("images.epub");
    let data = image_data(&bytes, "OEBPS/img/small.png").unwrap();
    assert!(data.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(image_data(&bytes, "OEBPS/img/missing.png"), None);
}

/// A cover file `t/c.xhtml` holding `body`, with the package's
/// `cover-image` `art/c.png`.
fn cover_with(body: &str) -> Vec<String> {
    let opf = r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest>
        <item id="c" href="t/c.xhtml" media-type="application/xhtml+xml"/>
        <item id="i" href="art/c.png" media-type="image/png" properties="cover-image"/>
        </manifest><spine><itemref idref="c"/></spine></package>"#;
    let c = format!(r#"<html xmlns="http://www.w3.org/1999/xhtml"><body>{body}</body></html>"#);
    let bytes = zip_of(&[
        ("META-INF/container.xml", CONTAINER),
        ("p.opf", opf),
        ("t/c.xhtml", &c),
    ]);
    cover_of(&open(&bytes, 8 << 20).ok().unwrap())
}

#[test]
fn the_first_image_comes_before_the_packages_cover() {
    assert_eq!(
        cover_with(r#"<img src="../img/x.png"/>"#),
        ["img/x.png", "art/c.png"]
    );
    assert_eq!(
        cover_with(r#"<img src="y.png"/>"#),
        ["t/y.png", "art/c.png"]
    );
}

#[test]
fn a_cover_image_loses_its_fragment() {
    assert_eq!(
        cover_with(r#"<img src="../img/x.png#top"/>"#),
        ["img/x.png", "art/c.png"]
    );
}

#[test]
fn the_same_image_is_named_once() {
    assert_eq!(cover_with(r#"<img src="../art/c.png"/>"#), ["art/c.png"]);
}

#[test]
fn a_chapter_with_a_bare_ampersand_and_an_undeclared_prefix_is_read() {
    let opf = r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest>
        <item id="a" href="a.xhtml" media-type="application/xhtml+xml"/>
        <item id="b" href="b.xhtml" media-type="application/xhtml+xml"/>
        </manifest><spine><itemref idref="a"/><itemref idref="b"/></spine></package>"#;
    let a = r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><p>First.</p></body></html>"#;
    let b = r#"<html xmlns="http://www.w3.org/1999/xhtml"><body epub:type="bodymatter"><p>Tom & Jerry</p></body></html>"#;
    let bytes = zip_of(&[
        ("META-INF/container.xml", CONTAINER),
        ("p.opf", opf),
        ("a.xhtml", a),
        ("b.xhtml", b),
    ]);
    let book = open(&bytes, 8 << 20).ok().unwrap();
    match &book.parts[1].kind {
        PartKind::Text(x) => assert_eq!(x.chars, "Tom & Jerry".len()),
        other => panic!("{}", kind(other)),
    }
}

/// A one-chapter book whose package file has `metadata`.
fn with_metadata(metadata: &str) -> Vec<u8> {
    let opf = opf_with(false, false).replace("<metadata/>", metadata);
    zip_of(&[
        ("META-INF/container.xml", CONTAINER),
        ("p.opf", &opf),
        ("a.xhtml", A),
    ])
}

#[test]
fn a_package_with_a_bare_ampersand_and_an_undeclared_prefix_is_read() {
    let bytes = with_metadata(
        r#"<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Tom & Jerry</dc:title><dc:creator opf:role="aut">Ann &amp; Bo</dc:creator></metadata>"#,
    );
    let book = open(&bytes, 8 << 20).ok().unwrap();
    assert_eq!(book.meta.title.as_deref(), Some("Tom & Jerry"));
    assert_eq!(book.meta.creators, ["Ann & Bo"]);
    assert_eq!(kind(&book.parts[0].kind), "Text");
}

#[test]
fn a_package_with_an_html_entity_is_read() {
    let bytes = with_metadata("<metadata><title>Caf&eacute;</title></metadata>");
    let book = open(&bytes, 8 << 20).ok().unwrap();
    assert_eq!(book.meta.title.as_deref(), Some("Café"));
}

#[test]
fn a_well_formed_packages_own_entity_is_kept() {
    // Its own meaning, not HTML's.
    let opf = format!(
        "<!DOCTYPE package [<!ENTITY eacute \"e-acute\">]>{}",
        opf_with(false, false).replace(
            "<metadata/>",
            "<metadata><title>&eacute;</title></metadata>"
        )
    );
    let bytes = zip_of(&[
        ("META-INF/container.xml", CONTAINER),
        ("p.opf", &opf),
        ("a.xhtml", A),
    ]);
    let book = open(&bytes, 8 << 20).ok().unwrap();
    assert_eq!(book.meta.title.as_deref(), Some("e-acute"));
}

#[test]
fn a_container_with_a_bare_ampersand_and_an_undeclared_prefix_is_read() {
    let container = CONTAINER
        .replace("p.opf", "Tom & Jerry.opf")
        .replace("<rootfile ", r#"<rootfile x:by="someone" "#);
    let bytes = zip_of(&[
        ("META-INF/container.xml", &container),
        ("Tom & Jerry.opf", &opf_with(false, false)),
        ("a.xhtml", A),
    ]);
    assert_eq!(open(&bytes, 8 << 20).ok().unwrap().parts.len(), 1);
}

#[test]
fn a_package_past_putting_right_is_refused() {
    let whole = opf_with(false, false);
    for opf in [
        "",
        "Tom & Jerry",
        &whole[..whole.len() - 12],
        "<html>Tom & Jerry</html>",
    ] {
        let bytes = zip_of(&[
            ("META-INF/container.xml", CONTAINER),
            ("p.opf", opf),
            ("a.xhtml", A),
        ]);
        assert_eq!(
            open(&bytes, 8 << 20).err(),
            Some(EpubError::NoPackage),
            "{opf}"
        );
    }
}

/// A book of `chapters`, each a head and a body, with the other `files`.
fn styled_book(chapters: &[(&str, &str)], files: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut items, mut spine) = (String::new(), String::new());
    let mut pages = Vec::new();
    for (n, (head, body)) in chapters.iter().enumerate() {
        items += &format!(
            r#"<item id="c{n}" href="text/c{n}.xhtml" media-type="application/xhtml+xml"/>"#
        );
        spine += &format!(r#"<itemref idref="c{n}"/>"#);
        pages.push((
            format!("text/c{n}.xhtml"),
            format!("<html><head>{head}</head><body>{body}</body></html>"),
        ));
    }
    let opf = format!(
        r#"<package xmlns="http://www.idpf.org/2007/opf"><manifest>{items}</manifest><spine>{spine}</spine></package>"#
    );
    let mut all: Vec<(&str, &[u8])> = vec![
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("p.opf", opf.as_bytes()),
    ];
    all.extend(pages.iter().map(|(n, d)| (n.as_str(), d.as_bytes())));
    all.extend(files);
    zip_of_bytes(&all)
}

/// Which of the chapters begin with a paragraph in italics.
fn italic_chapters(book: &[u8]) -> Vec<bool> {
    use noido_blocks::{BlockKind, Style};
    let book = open(book, 8 << 20).ok().unwrap();
    (book.parts.iter())
        .map(|part| {
            let PartKind::Text(x) = &part.kind else {
                panic!("{} is not text", part.path)
            };
            let BlockKind::Paragraph(text) = &x.tree.blocks[0].kind else {
                panic!("no paragraph")
            };
            text.styles.iter().any(|s| s.style == Style::Emphasis)
        })
        .collect()
}

const ITALIC: &[u8] = b"p { font-style: italic }";

#[test]
fn a_linked_sheet_applies() {
    let link = |href: &str| format!(r#"<link rel="stylesheet" type="text/css" href="{href}"/>"#);
    for (href, applies) in [
        ("../css/a%20b.css", true),
        ("../css/a b.css", true),
        ("/css/a b.css", true),
        ("../css/none.css", false),
        ("https://example.com/css/a b.css", false),
        ("//css/a b.css", false),
    ] {
        let book = styled_book(&[(&link(href), "<p>a</p>")], &[("css/a b.css", ITALIC)]);
        assert_eq!(italic_chapters(&book), [applies], "{href}");
    }
}

#[test]
fn a_sheet_in_any_encoding_applies() {
    let link = r#"<link rel="stylesheet" href="../a.css"/>"#;
    let marked = [b"\xEF\xBB\xBF".as_slice(), ITALIC].concat();
    let latin = [
        b"@charset \"iso-8859-1\"; /* caf\xE9 */ ".as_slice(),
        ITALIC,
    ]
    .concat();
    for sheet in [marked, latin] {
        let book = styled_book(&[(link, "<p>a</p>")], &[("a.css", &sheet)]);
        assert_eq!(italic_chapters(&book), [true]);
    }
}

#[test]
fn an_encrypted_sheet_is_skipped() {
    let link = r#"<link rel="stylesheet" href="../a.css"/>"#;
    let encryption = br#"<encryption><CipherReference URI="a.css"/></encryption>"#;
    let book = styled_book(
        &[(link, "<p>a</p>")],
        &[("a.css", ITALIC), ("META-INF/encryption.xml", encryption)],
    );
    assert_eq!(italic_chapters(&book), [false]);
}

/// A sheet `size` bytes long, that makes paragraphs italic.
fn padded(size: usize) -> Vec<u8> {
    let mut sheet = ITALIC.to_vec();
    sheet.resize(size, b' ');
    sheet
}

#[test]
fn a_sheet_that_chapters_share_is_read_once() {
    // Read again, it would be past what a book may have.
    let chapter = (r#"<link rel="stylesheet" href="../a.css"/>"#, "<p>a</p>");
    let book = styled_book(&[chapter; 3], &[("a.css", &padded(700_000))]);
    assert_eq!(italic_chapters(&book), [true; 3]);
}

#[test]
fn css_past_a_megabyte_is_skipped() {
    let link = |name: &str| format!(r#"<link rel="stylesheet" href="../{name}"/>"#);
    let (big, small) = (link("big.css"), link("small.css"));
    let own = |n: usize| {
        let sheet = padded(400_000 + n);
        format!("<style>{}</style>", String::from_utf8_lossy(&sheet))
    };
    let own = [own(0), own(1), own(2)];
    let files: &[(&str, &[u8])] = &[("big.css", &padded(1 << 20)), ("small.css", ITALIC)];
    let p = "<p>a</p>";
    let book = styled_book(&[(&big, p), (&small, p), (&big, p)], files);
    assert_eq!(italic_chapters(&book), [true, false, true]);
    let book = styled_book(
        &[(&own[0], p), (&own[1], p), (&own[2], p), (&small, p)],
        files,
    );
    assert_eq!(italic_chapters(&book), [true, true, false, true]);
    let over: &[(&str, &[u8])] = &[("big.css", &padded((1 << 20) + 1)), ("small.css", ITALIC)];
    let book = styled_book(&[(&big, p), (&small, p)], over);
    assert_eq!(italic_chapters(&book), [false, true]);
}

#[test]
fn hidden_text_moves_no_place_after_it() {
    let body = "<p>One.</p><p class='h'>Hidden.</p><p id='two'>Two.</p>";
    let head = "<style>.h {display: none}</style>";
    let both = open(&styled_book(&[("", body), (head, body)], &[]), 8 << 20);
    let both = both.ok().unwrap();
    let [PartKind::Text(plain), PartKind::Text(styled)] =
        [&both.parts[0].kind, &both.parts[1].kind]
    else {
        panic!()
    };
    assert_eq!((plain.chars, &plain.ids), (styled.chars, &styled.ids));
    assert_eq!((plain.tree.blocks.len(), styled.tree.blocks.len()), (3, 2));
    assert_eq!(plain.tree.blocks[2], styled.tree.blocks[1]);
}

#[test]
fn the_usual_paragraph_is_that_of_the_whole_book() {
    use noido_blocks::First;
    let head = "<style>p {margin: 0; text-indent: 0} .i {text-indent: 1.5em}</style>";
    let long = "<p class='i'>Longer than what is in the first chapter.</p>";
    let book = styled_book(&[(head, "<p>Flush.</p>"), (head, long)], &[]);
    let book = open(&book, 8 << 20).ok().unwrap();
    let firsts: Vec<First> = (book.parts.iter())
        .map(|part| match &part.kind {
            PartKind::Text(x) => x.tree.blocks[0].look.first,
            _ => panic!(),
        })
        .collect();
    assert_eq!(firsts, [First::Flush, First::House]);
}

#[test]
fn a_style_that_chapters_repeat_is_read_once() {
    let own = String::from_utf8(padded(700_000)).unwrap();
    let own = format!("<style>{own}</style>");
    let book = styled_book(&[(own.as_str(), "<p>a</p>"); 3], &[]);
    assert_eq!(italic_chapters(&book), [true; 3]);
}
