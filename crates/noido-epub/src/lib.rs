//! noido EPUB: an EPUB's container, package and spine, read from a ZIP
//! held in memory into parts. Pure: bytes in, parts out.
//!
//! A part is a spine item and its number is its place in the spine
//! (`linear="no"` is ignored), so every itemref yields exactly one part.
//! Its stylesheets are read with the parts that name them, up to
//! [`MAX_CSS`]. Fonts are never read; an image is read on request, by `image_size`
//! and `image_data`.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{Cursor, Read};
use std::sync::Arc;

use noido_blocks::css::{MOST_WORK, Sheet};
use noido_blocks::xhtml::{self, Sheets, Xhtml};
use noido_image::MAX_ENTRY_BYTES;
use percent_encoding::percent_decode_str;
use roxmltree::{Document, Node, ParsingOptions};
use zip::ZipArchive;

mod toc;

/// The container, package and encryption files are small; this bounds
/// their reads whatever a header says.
const MAX_XML: u64 = 4 * 1024 * 1024;

/// The most CSS read of a book, in bytes; a sheet that would pass it is
/// skipped. Real books have a tenth of it.
const MAX_CSS: usize = 1024 * 1024;

pub struct Epub {
    pub meta: Meta,
    pub parts: Vec<Part>,
    /// From the nav document, else the NCX; empty when there is neither.
    pub toc: Vec<TocEntry>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    pub title: Option<String>,
    pub creators: Vec<String>,
    pub language: Option<String>,
    pub subject: Option<String>,
}

pub struct Part {
    /// Its path in the container, percent-decoded ("OEBPS/text/ch 2.xhtml").
    /// Empty when the itemref names nothing in the manifest.
    pub path: String,
    pub kind: PartKind,
}

pub enum PartKind {
    Text(Xhtml),
    /// The first spine item when it is an image itself, or has no
    /// text (only whitespace) and holds an image (an `<img>` or an svg
    /// `<image>`) or is marked as the cover (the
    /// package's guide, or `epub:type`). A marked cover with text stays
    /// `Text`.
    Cover {
        /// The cover's image as container paths, to be tried in turn
        /// (the first that can be read is it): the spine item itself
        /// when it is an image; else the part's first image, then the
        /// manifest's `cover-image`, else the item `<meta name="cover">`
        /// names. Empty when there is none.
        images: Vec<String>,
    },
    /// An image straight in the spine, not first.
    Image,
    /// Couldn't be read: missing from the manifest or the ZIP, not
    /// UTF-8, not well-formed.
    Unreadable,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TocEntry {
    pub title: String,
    pub href: String,
    pub children: Vec<TocEntry>,
}

#[derive(Debug, PartialEq)]
pub enum EpubError {
    NotZip,
    NoContainer,
    NoPackage,
    EmptySpine,
    Drm,
    /// The spine's XHTML, uncompressed, in bytes.
    TooLarge(usize),
}

impl fmt::Display for EpubError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotZip => f.write_str("not a readable EPUB: not a ZIP archive"),
            Self::NoContainer => f.write_str("not a readable EPUB: no container"),
            Self::NoPackage => f.write_str("not a readable EPUB: no package"),
            Self::EmptySpine => f.write_str("not a readable EPUB: the spine is empty"),
            Self::Drm => f.write_str("this EPUB is DRM-protected"),
            Self::TooLarge(n) => write!(
                f,
                "too large to typeset ({} MB; the limit is 8 MB)",
                n.div_ceil(1024 * 1024)
            ),
        }
    }
}

impl std::error::Error for EpubError {}

const CONTAINER: &str = "META-INF/container.xml";

/// Cheap: the first entry is `mimetype` reading application/epub+zip,
/// or the archive holds META-INF/container.xml.
pub fn is_epub(bytes: &[u8]) -> bool {
    let Ok(mut zip) = ZipArchive::new(Cursor::new(bytes)) else {
        return false;
    };
    if let Ok(mut first) = zip.by_index(0)
        && first.name_raw() == b"mimetype"
        && let Some(data) = read_capped(&mut first, 64)
        && data.starts_with(b"application/epub+zip")
    {
        return true;
    }
    zip.by_name(CONTAINER).is_ok()
}

/// `limit`: the most uncompressed spine XHTML read, in bytes.
pub fn open(bytes: &[u8], limit: usize) -> Result<Epub, EpubError> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| EpubError::NotZip)?;
    let container = read_text(&mut zip, CONTAINER).ok_or(EpubError::NoContainer)?;
    let package_path = package_path(container).ok_or(EpubError::NoPackage)?;
    let package = read_text(&mut zip, &package_path).ok_or(EpubError::NoPackage)?;
    read_xml(package, |doc| {
        read_package(&doc, &package_path, &mut zip, limit)
    })
    .ok_or(EpubError::NoPackage)?
}

/// The book whose package file, at `package_path`, is `doc`.
fn read_package(
    doc: &Document,
    package_path: &str,
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    limit: usize,
) -> Result<Epub, EpubError> {
    let root = doc.root_element();
    if root.tag_name().name() != "package" {
        return Err(EpubError::NoPackage);
    }
    let dir = package_path.rsplit_once('/').map_or("", |(d, _)| d);

    let mut manifest: Vec<Item> = Vec::new();
    for item in descendants(root, "item") {
        if let (Some(id), Some(href)) = (item.attribute("id"), item.attribute("href")) {
            manifest.push(Item {
                id,
                path: in_dir(dir, href),
                image: item
                    .attribute("media-type")
                    .is_some_and(|t| t.starts_with("image/")),
                nav: has_property(item, "nav"),
                cover_image: has_property(item, "cover-image"),
            });
        }
    }
    let spine: Vec<Option<&Item>> = descendants(root, "itemref")
        .filter_map(|r| r.attribute("idref"))
        .map(|idref| manifest.iter().find(|i| i.id == idref))
        .collect();
    if spine.is_empty() {
        return Err(EpubError::EmptySpine);
    }

    let encrypted = read_text(zip, "META-INF/encryption.xml")
        .and_then(|encryption| read_xml(encryption, |doc| encrypted_paths(&doc)))
        .unwrap_or_default();
    if spine.iter().flatten().any(|i| encrypted.contains(&i.path)) {
        return Err(EpubError::Drm);
    }

    // The declared sizes first, so nothing is inflated for a book that is
    // too large anyway.
    let mut declared = 0usize;
    for item in spine.iter().flatten().filter(|i| !i.image) {
        if let Ok(entry) = zip.by_name(&item.path) {
            declared = declared.saturating_add(entry.size() as usize);
        }
    }
    if declared > limit {
        return Err(EpubError::TooLarge(declared));
    }

    let guide_cover = descendants(root, "reference")
        .find(|r| r.attribute("type") == Some("cover"))
        .and_then(|r| r.attribute("href"))
        .map(|href| in_dir(dir, href));

    // The manifest's own word for the cover's image, for a cover file
    // that holds none.
    let manifest_cover = manifest
        .iter()
        .find(|i| i.cover_image)
        .or_else(|| {
            descendants(root, "meta")
                .find(|m| m.attribute("name") == Some("cover"))
                .and_then(|m| m.attribute("content"))
                .and_then(|id| manifest.iter().find(|i| i.id == id))
        })
        .map(|i| i.path.clone());

    let mut sheets = BookSheets {
        read: HashMap::new(),
        embedded: HashMap::new(),
        left: MAX_CSS,
        work: MOST_WORK,
    };
    let mut parts = Vec::with_capacity(spine.len());
    let mut read = 0usize;
    for (place, item) in spine.iter().enumerate() {
        let first = place == 0;
        let Some(item) = item else {
            parts.push(Part {
                path: String::new(),
                kind: PartKind::Unreadable,
            });
            continue;
        };
        let kind = if item.image {
            if first {
                PartKind::Cover {
                    images: vec![item.path.clone()],
                }
            } else {
                PartKind::Image
            }
        } else {
            // A lying header can't inflate past what is left of the limit.
            // The zip crate already refuses to read past an entry's declared
            // size; this cap is a backstop should it stop doing so.
            let left = (limit - read) as u64;
            let data = zip
                .by_name(&item.path)
                .ok()
                .and_then(|mut entry| read_capped(&mut entry, left.saturating_add(1)));
            match data {
                Some(data) => {
                    read += data.len();
                    if read > limit {
                        return Err(EpubError::TooLarge(read));
                    }
                    let mut sheets = PartSheets {
                        path: &item.path,
                        zip: &mut *zip,
                        encrypted: &encrypted,
                        book: &mut sheets,
                    };
                    match xhtml::parse_styled(&data, &mut sheets) {
                        Ok(x) => {
                            let marked = x.cover || guide_cover.as_deref() == Some(&item.path);
                            if first && !x.has_text && (marked || x.first_image.is_some()) {
                                // A fragment names a place in the image
                                // file, not another file.
                                let mut images: Vec<String> = x
                                    .first_image
                                    .as_deref()
                                    .map(|src| {
                                        let path = resolve(&item.path, src);
                                        path.split('#').next().unwrap_or_default().to_string()
                                    })
                                    .into_iter()
                                    .collect();
                                images
                                    .extend(manifest_cover.clone().filter(|m| !images.contains(m)));
                                PartKind::Cover { images }
                            } else {
                                PartKind::Text(x)
                            }
                        }
                        Err(()) => PartKind::Unreadable,
                    }
                }
                None => PartKind::Unreadable,
            }
        };
        parts.push(Part {
            path: item.path.clone(),
            kind,
        });
    }

    // How a paragraph is set is told against the rest of the book.
    let mut trees: Vec<_> = (parts.iter_mut())
        .filter_map(|part| match &mut part.kind {
            PartKind::Text(x) => Some(&mut x.tree),
            _ => None,
        })
        .collect();
    noido_blocks::settle(&mut trees);

    let ncx = descendants(root, "spine")
        .next()
        .and_then(|s| s.attribute("toc"))
        .and_then(|id| manifest.iter().find(|i| i.id == id));
    let mut toc = manifest
        .iter()
        .find(|i| i.nav)
        .and_then(|nav| read_text(zip, &nav.path).map(|t| toc::from_nav(&t, &nav.path)))
        .unwrap_or_default();
    if toc.is_empty()
        && let Some(ncx) = ncx
        && let Some(text) = read_text(zip, &ncx.path)
    {
        toc = toc::from_ncx(&text, &ncx.path);
    }

    Ok(Epub {
        meta: metadata(root),
        parts,
        toc,
    })
}

/// The stylesheets of a book.
struct BookSheets {
    /// By container path; None for one that can't be read.
    read: HashMap<String, Option<Arc<Sheet>>>,
    /// Those of `<style>`s, by their text: many books repeat one in every
    /// chapter.
    embedded: HashMap<String, Arc<Sheet>>,
    /// The bytes left of [`MAX_CSS`].
    left: usize,
    /// What is left of [`MOST_WORK`].
    work: usize,
}

impl BookSheets {
    fn parse(&mut self, css: &[u8]) -> Option<Arc<Sheet>> {
        self.left = self.left.checked_sub(css.len())?;
        // What noido reads of a sheet is ASCII in any encoding books use,
        // so a letter lost in a comment or a font's name does no harm.
        let css = css.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(css);
        Some(Arc::new(Sheet::parse(&String::from_utf8_lossy(css))))
    }
}

/// The stylesheets of the part at `path`.
struct PartSheets<'a, 'z> {
    path: &'a str,
    zip: &'a mut ZipArchive<Cursor<&'z [u8]>>,
    encrypted: &'a HashSet<String>,
    book: &'a mut BookSheets,
}

impl Sheets for PartSheets<'_, '_> {
    fn linked(&mut self, href: &str) -> Option<Arc<Sheet>> {
        // On the web, not in the book.
        if href.contains("://") || href.starts_with("//") {
            return None;
        }
        let path = resolve(self.path, href);
        let path = path.split('#').next().unwrap_or_default();
        if let Some(sheet) = self.book.read.get(path) {
            return sheet.clone();
        }
        let left = self.book.left as u64;
        let css = (!self.encrypted.contains(path))
            .then(|| self.zip.by_name(path).ok())
            .flatten()
            .filter(|entry| entry.size() <= left)
            .and_then(|mut entry| read_capped(&mut entry, left + 1));
        let sheet = css.and_then(|css| self.book.parse(&css));
        self.book.read.insert(path.to_string(), sheet.clone());
        sheet
    }

    fn embedded(&mut self, css: &str) -> Option<Arc<Sheet>> {
        if let Some(sheet) = self.book.embedded.get(css) {
            return Some(sheet.clone());
        }
        let sheet = self.book.parse(css.as_bytes())?;
        (self.book.embedded).insert(css.to_string(), sheet.clone());
        Some(sheet)
    }

    fn work_left(&mut self) -> Option<&mut usize> {
        Some(&mut self.book.work)
    }
}

struct Item<'a> {
    id: &'a str,
    path: String,
    image: bool,
    nav: bool,
    cover_image: bool,
}

fn has_property(item: Node, property: &str) -> bool {
    item.attribute("properties")
        .is_some_and(|p| p.split_whitespace().any(|t| t == property))
}

/// The entry at the container path `path`, if it is declared no larger
/// than [`MAX_ENTRY_BYTES`].
fn open_entry<'a, 'b>(
    zip: &'a mut ZipArchive<Cursor<&'b [u8]>>,
    path: &str,
) -> Option<zip::read::ZipFile<'a, Cursor<&'b [u8]>>> {
    let entry = zip.by_name(path).ok()?;
    (entry.size() <= MAX_ENTRY_BYTES).then_some(entry)
}

/// An image's size, read from its header alone. `None` when the entry
/// is missing, declared over [`MAX_ENTRY_BYTES`], has no readable
/// header, or a size that isn't decoded (see [`noido_image::can_decode`]).
pub fn image_size(bytes: &[u8], path: &str) -> Option<(u32, u32)> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut entry = open_entry(&mut zip, path)?;
    let (data, size) = noido_image::read_header(&mut entry);
    size.filter(|&size| noido_image::can_decode(&data, size))
}

/// An image's whole entry, read no further than [`MAX_ENTRY_BYTES`].
pub fn image_data(bytes: &[u8], path: &str) -> Option<Vec<u8>> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut entry = open_entry(&mut zip, path)?;
    read_capped(&mut entry, MAX_ENTRY_BYTES)
}

fn read_capped(reader: &mut impl Read, cap: u64) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    reader.take(cap).read_to_end(&mut data).ok()?;
    Some(data)
}

fn read_text(zip: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Option<String> {
    let mut entry = zip.by_name(name).ok()?;
    let data = read_capped(&mut entry, MAX_XML)?;
    String::from_utf8(data)
        .ok()
        .map(|s| s.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(s))
}

/// An XML file of the container. Real books carry a DOCTYPE (the OEB
/// package, the NCX); roxmltree reads it without fetching anything.
fn parse_xml(text: &str) -> Result<Document<'_>, roxmltree::Error> {
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    Document::parse_with_options(text, options)
}

/// Hands `text`, an XML file of the container, to `f`: as it is when it
/// is well-formed, else read as leniently as a chapter. `None` when it
/// can't be read that way either.
fn read_xml<R>(text: String, f: impl for<'input> FnOnce(Document<'input>) -> R) -> Option<R> {
    if let Ok(doc) = parse_xml(&text) {
        return Some(f(doc));
    }
    xhtml::read_leniently(xhtml::replace_entities(&text), f)
}

fn package_path(container: String) -> Option<String> {
    read_xml(container, |doc| {
        descendants(doc.root_element(), "rootfile")
            .find(|r| r.attribute("media-type") == Some("application/oebps-package+xml"))
            .and_then(|r| r.attribute("full-path"))
            .map(|p| in_dir("", p))
    })?
}

/// The paths of the files that `doc`, the encryption file, names.
fn encrypted_paths(doc: &Document) -> HashSet<String> {
    descendants(doc.root_element(), "CipherReference")
        .filter_map(|r| r.attribute("URI"))
        .map(|uri| in_dir("", uri))
        .collect()
}

fn descendants<'a, 'i>(
    root: Node<'a, 'i>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'i>> {
    root.descendants()
        .filter(move |n| n.is_element() && n.tag_name().name() == name)
}

fn metadata(root: Node) -> Meta {
    let mut meta = Meta::default();
    let Some(md) = descendants(root, "metadata").next() else {
        return meta;
    };
    for node in md.children().filter(Node::is_element) {
        let text = node.text().map(str::trim).filter(|t| !t.is_empty());
        let Some(text) = text else { continue };
        match node.tag_name().name() {
            "title" if meta.title.is_none() => meta.title = Some(text.to_string()),
            "creator" => meta.creators.push(text.to_string()),
            "language" if meta.language.is_none() => meta.language = Some(text.to_string()),
            "subject" if meta.subject.is_none() => meta.subject = Some(text.to_string()),
            _ => {}
        }
    }
    meta
}

/// `href`, as written in the file at `base_path`, as a container path
/// with its fragment: "path" or "path#fragment". A bare "#fragment" is
/// `base_path`'s own. Path and fragment are percent-decoded, so the
/// fragment is an id as the file writes it; `..` is resolved.
pub fn resolve(base_path: &str, href: &str) -> String {
    let (path, fragment) = match href.split_once('#') {
        Some((path, fragment)) => (path, Some(fragment)),
        None => (href, None),
    };
    let dir = base_path.rsplit_once('/').map_or("", |(d, _)| d);
    let mut out = if path.is_empty() {
        base_path.to_string()
    } else {
        in_dir(dir, path)
    };
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(&percent_decode_str(fragment).decode_utf8_lossy());
    }
    out
}

/// A path in the container: `href` against `dir`, its fragment dropped,
/// percent-decoded, `.` and `..` resolved.
fn in_dir(dir: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or_default();
    let decoded = percent_decode_str(href).decode_utf8_lossy();
    let mut out: Vec<&str> = if decoded.starts_with('/') {
        Vec::new()
    } else {
        dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for seg in decoded.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    out.join("/")
}
