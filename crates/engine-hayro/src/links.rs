//! Link annotations and their destinations, read from the page's raw
//! dictionaries: hayro has no annotation API.

use std::collections::{HashMap, HashSet};

use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::object::{
    Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, String as PdfString,
};
use hayro::kurbo::{Affine, Point};
use noido_engine::{Destination, Link, LinkTarget, PageStep, Rect, Target};

use crate::entries::Entries;
use crate::pdf_string::decode_untrimmed;

/// Name trees deeper than this are treated as broken (or cyclic).
const MAX_TREE_DEPTH: usize = 32;

/// Each page's object identifier, to turn destination references into
/// page indices.
pub(crate) type PageIndex = HashMap<ObjectIdentifier, usize>;

pub(crate) fn page_index(pdf: &Pdf) -> PageIndex {
    pdf.pages()
        .iter()
        .enumerate()
        .filter_map(|(i, page)| page.raw().obj_id().map(|id| (id, i)))
        .collect()
}

/// The links on page `page`, in annotation order. Links that can't be
/// read, or whose action isn't one of those in [`target`], are left out.
pub(crate) fn page_links(pdf: &Pdf, index: &PageIndex, page: usize) -> Vec<Link> {
    let Some(this) = pdf.pages().get(page) else {
        return Vec::new();
    };
    let Some(annots) = this.raw().get::<Array>(b"Annots") else {
        return Vec::new();
    };
    let transform = this.initial_transform(true).to_kurbo();
    let (width, height) = this.render_dimensions();
    let mut entries = Entries::new(pdf);
    annots
        .raw_iter()
        .filter_map(|annot| match entries.object(annot) {
            Some(Object::Dict(annot)) => Some(annot),
            _ => None,
        })
        .filter(|annot| {
            annot
                .get::<Name>(b"Subtype")
                .is_some_and(|s| &*s == b"Link")
        })
        .filter_map(|annot| {
            let target = target(pdf, index, &annot)?;
            let areas: Vec<Rect> = areas(&annot)
                .into_iter()
                .filter_map(|(min, max)| page_rect(transform, min, max, width, height))
                .collect();
            (!areas.is_empty()).then_some(Link { areas, target })
        })
        .collect()
}

/// The link's areas in PDF space, as (min, max) corners: from
/// `/QuadPoints` when it has a usable one, else from `/Rect`.
fn areas(annot: &Dict<'_>) -> Vec<(Point, Point)> {
    if let Some(quads) = numbers(annot, b"QuadPoints")
        && !quads.is_empty()
        && quads.len().is_multiple_of(8)
    {
        return quads
            .chunks(8)
            .map(|q| {
                let xs = [q[0], q[2], q[4], q[6]];
                let ys = [q[1], q[3], q[5], q[7]];
                let min = |v: [f64; 4]| v.into_iter().fold(f64::INFINITY, f64::min);
                let max = |v: [f64; 4]| v.into_iter().fold(f64::NEG_INFINITY, f64::max);
                (Point::new(min(xs), min(ys)), Point::new(max(xs), max(ys)))
            })
            .collect();
    }
    match numbers(annot, b"Rect").as_deref() {
        Some(&[x0, y0, x1, y1]) => vec![(
            Point::new(x0.min(x1), y0.min(y1)),
            Point::new(x0.max(x1), y0.max(y1)),
        )],
        _ => Vec::new(),
    }
}

/// The array `key` as numbers; `None` when it is missing or any entry
/// isn't a finite number, references resolved. hayro's resolving
/// iterator ends early, silently, at a reference it can't resolve, so
/// its count is checked against the raw entries'. (An entry hayro can't
/// read at all ends both iterators alike, and isn't caught.)
fn numbers(dict: &Dict<'_>, key: &[u8]) -> Option<Vec<f64>> {
    let array = dict.get::<Array>(key)?;
    let values: Vec<f64> = array
        .iter::<Object>()
        .map(|o| match o {
            Object::Number(n) => Some(n.as_f64()).filter(|v| v.is_finite()),
            _ => None,
        })
        .collect::<Option<_>>()?;
    (values.len() == array.raw_iter().count()).then_some(values)
}

/// A PDF-space box in page points, upright and clipped to the page;
/// `None` when nothing of it is on the page, or a corner isn't finite.
fn page_rect(transform: Affine, min: Point, max: Point, width: f32, height: f32) -> Option<Rect> {
    let corners = [
        transform * min,
        transform * Point::new(max.x, min.y),
        transform * max,
        transform * Point::new(min.x, max.y),
    ];
    if !corners.iter().all(|p| p.is_finite()) {
        return None;
    }
    let low = |v: fn(&Point) -> f64| corners.iter().map(v).fold(f64::INFINITY, f64::min);
    let high = |v: fn(&Point) -> f64| corners.iter().map(v).fold(f64::NEG_INFINITY, f64::max);
    // Each edge is clipped before the cast, so a huge box can't become
    // infinite in f32; the clipped edges are then compared and
    // subtracted in f32 (the page's sides are exact there).
    let clip = |v: f64, max: f32| v.max(0.0).min(f64::from(max)) as f32;
    let (left, right) = (clip(low(|p| p.x), width), clip(high(|p| p.x), width));
    let (top, bottom) = (clip(low(|p| p.y), height), clip(high(|p| p.y), height));
    (left < right && top < bottom).then_some(Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    })
}

/// Where a link or an outline item goes: its `/Dest`, or, without one
/// that can be resolved, its `/A`.
pub(crate) fn target(pdf: &Pdf, index: &PageIndex, annot: &Dict<'_>) -> Option<LinkTarget> {
    if let Some(dest) = annot
        .get::<Object>(b"Dest")
        .and_then(|dest| destination(pdf, index, dest))
    {
        return Some(LinkTarget::Internal(dest));
    }
    let action = annot.get::<Dict>(b"A")?;
    let kind = action.get::<Name>(b"S")?;
    match &*kind {
        b"GoTo" => destination(pdf, index, action.get::<Object>(b"D")?).map(LinkTarget::Internal),
        b"URI" => {
            let uri = action.get::<PdfString>(b"URI")?;
            Some(LinkTarget::Web(
                std::string::String::from_utf8_lossy(uri.as_bytes()).into_owned(),
            ))
        }
        b"Named" => match &*action.get::<Name>(b"N")? {
            b"NextPage" => Some(LinkTarget::Step(PageStep::Next)),
            b"PrevPage" => Some(LinkTarget::Step(PageStep::Previous)),
            b"FirstPage" => Some(LinkTarget::Step(PageStep::First)),
            b"LastPage" => Some(LinkTarget::Step(PageStep::Last)),
            _ => None,
        },
        b"GoToR" => Some(LinkTarget::File {
            file: file_name(action.get::<Object>(b"F")?)?,
            place: action.get::<Object>(b"D").and_then(place_elsewhere),
        }),
        // Launch among them: it could start a program.
        _ => None,
    }
}

/// The name in a file specification: a string, or a dictionary with one.
/// As it is given: whether it may be opened is for the app to say. One
/// longer than [`MAX_FILE_NAME`] is as none.
fn file_name(spec: Object<'_>) -> Option<String> {
    let name = |bytes: PdfString| {
        if bytes.len() > MAX_FILE_NAME {
            return None;
        }
        let marked = bytes.starts_with(&[0xFE, 0xFF]) || bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
        // Many write UTF-8 without saying so.
        let name = match std::str::from_utf8(&bytes) {
            Ok(utf8) if !marked => utf8.to_owned(),
            _ => decode_untrimmed(&bytes),
        };
        // Decoded, it can be twice as long.
        (1..=MAX_FILE_NAME).contains(&name.len()).then_some(name)
    };
    match spec {
        Object::String(bytes) => name(bytes),
        // Of the web, where it says so.
        Object::Dict(spec) if spec.get::<Name>(b"FS").is_some_and(|fs| &*fs == b"URL") => None,
        Object::Dict(spec) => [&b"UF"[..], b"F"]
            .into_iter()
            .find_map(|key| name(spec.get::<PdfString>(key)?)),
        _ => None,
    }
}

/// A destination in another document: its page by number, or a name.
/// `None` for one that can't be told from here.
fn place_elsewhere(dest: Object<'_>) -> Option<Target> {
    let named = |name: &[u8]| {
        let name = std::str::from_utf8(name).ok()?;
        (1..=MAX_PLACE_NAME)
            .contains(&name.len())
            .then(|| Target::Named(name.to_owned()))
    };
    match dest {
        Object::Array(array) => match array.raw_iter().next()? {
            MaybeRef::NotRef(Object::Number(n)) => {
                usize::try_from(n.as_i64()).ok().map(Target::Page)
            }
            _ => None,
        },
        Object::String(name) => named(name.as_bytes()),
        Object::Name(name) => named(&name),
        _ => None,
    }
}

/// The longest name of another file, in bytes: no system opens a longer path,
/// and every link has a copy of its own.
const MAX_FILE_NAME: usize = 4096;

/// The longest name of a place that is taken to another file, in bytes: as
/// long as a PDF name may be, and short enough for noido to hand over.
const MAX_PLACE_NAME: usize = 127;

/// Where the destination named `name` goes, looked up as a link's named
/// destination is.
pub(crate) fn named_destination(pdf: &Pdf, index: &PageIndex, name: &[u8]) -> Option<Destination> {
    explicit(pdf, index, &named(pdf, name)?)
}

/// Resolves a destination: an array, or a name looked up in the document.
fn destination(pdf: &Pdf, index: &PageIndex, dest: Object<'_>) -> Option<Destination> {
    match dest {
        Object::Array(array) => explicit(pdf, index, &array),
        Object::String(name) => explicit(pdf, index, &named(pdf, name.as_bytes())?),
        Object::Name(name) => explicit(pdf, index, &named(pdf, &name)?),
        _ => None,
    }
}

/// The destination array for `name`: from the `/Names /Dests` tree, else
/// the catalog's older `/Dests` dictionary.
fn named<'a>(pdf: &'a Pdf, name: &[u8]) -> Option<Array<'a>> {
    let catalog = pdf.xref().get::<Dict>(pdf.xref().root_id())?;
    let value = catalog
        .get::<Dict>(b"Names")
        .and_then(|names| names.get::<Dict>(b"Dests"))
        .and_then(|tree| {
            let mut entries = Entries::new(pdf);
            lookup(pdf, &tree, name, 0, &mut HashSet::new(), &mut entries)
        })
        .or_else(|| catalog.get::<Dict>(b"Dests")?.get::<Object>(name))?;
    match value {
        Object::Array(array) => Some(array),
        Object::Dict(dict) => dict.get::<Array>(b"D"),
        _ => None,
    }
}

/// Looks `name` up in a name tree node. Each node is visited once, so
/// nodes shared between branches (or cycles) can't make it run long.
fn lookup<'a>(
    pdf: &'a Pdf,
    node: &Dict<'a>,
    name: &[u8],
    depth: usize,
    visited: &mut HashSet<ObjectIdentifier>,
    entries: &mut Entries<'a>,
) -> Option<Object<'a>> {
    if depth > MAX_TREE_DEPTH {
        return None;
    }
    if let Some(limits) = node.get::<Array>(b"Limits") {
        let limits: Vec<PdfString> = limits.iter::<PdfString>().collect();
        if let [low, high] = &limits[..]
            && (name < low.as_bytes() || name > high.as_bytes())
        {
            return None;
        }
    }
    if let Some(names) = node.get::<Array>(b"Names") {
        let mut names = names.raw_iter();
        while let (Some(key), Some(value)) = (names.next(), names.next()) {
            if let Some(Object::String(key)) = entries.object(key)
                && key.as_bytes() == name
            {
                return entries.object(value);
            }
        }
    }
    let kids = node.get::<Array>(b"Kids")?;
    for kid in kids.raw_iter() {
        let kid = match kid {
            MaybeRef::Ref(r) => {
                let id = ObjectIdentifier::from(r);
                if !visited.insert(id) {
                    continue;
                }
                pdf.xref().get::<Dict>(id)
            }
            MaybeRef::NotRef(Object::Dict(dict)) => Some(dict),
            MaybeRef::NotRef(_) => None,
        };
        if let Some(found) =
            kid.and_then(|kid| lookup(pdf, &kid, name, depth + 1, visited, entries))
        {
            return Some(found);
        }
    }
    None
}

/// The most entries a destination array has after its page: its kind and
/// four arguments.
const MAX_DEST_ENTRIES: usize = 5;

/// An explicit destination: `[page kind args…]`.
fn explicit(pdf: &Pdf, index: &PageIndex, array: &Array<'_>) -> Option<Destination> {
    let mut items = array.raw_iter();
    let page = match items.next()? {
        MaybeRef::Ref(r) => *index.get(&ObjectIdentifier::from(r))?,
        MaybeRef::NotRef(Object::Number(n)) => usize::try_from(n.as_i64()).ok()?,
        MaybeRef::NotRef(_) => return None,
    };
    let target = pdf.pages().get(page)?;
    let mut entries = Entries::new(pdf);
    let mut items = items
        .take(MAX_DEST_ENTRIES)
        .map(|item| entries.object(item));
    let kind = items.next().flatten();
    let args: Vec<Option<f64>> = items
        .map(|item| match item {
            Some(Object::Number(n)) => Some(n.as_f64()),
            _ => None,
        })
        .collect();
    let arg = |i: usize| args.get(i).copied().flatten();
    let (x, y) = match kind {
        Some(Object::Name(kind)) => match &*kind {
            b"XYZ" => (arg(0), arg(1)),
            b"FitH" | b"FitBH" => (None, arg(0)),
            b"FitV" | b"FitBV" => (arg(0), None),
            b"FitR" => (arg(0), arg(3)),
            _ => (None, None),
        },
        _ => (None, None),
    };
    let (x, y) = to_page(target.initial_transform(true).to_kurbo(), x, y);
    Some(Destination { page, x, y })
}

/// A PDF-space point with coordinates possibly missing, in page points.
/// An output coordinate is kept only if it doesn't depend on a missing
/// input (rotated pages swap the axes). A coordinate that isn't finite,
/// in the PDF or once in page points, counts as missing.
fn to_page(transform: Affine, x: Option<f64>, y: Option<f64>) -> (Option<f32>, Option<f32>) {
    let [a, b, c, d, e, f] = transform.as_coeffs();
    let (x, y) = (x.filter(|v| v.is_finite()), y.filter(|v| v.is_finite()));
    let (px, py) = (x.unwrap_or(0.0), y.unwrap_or(0.0));
    let known = |coeff_x: f64, coeff_y: f64| {
        (coeff_x == 0.0 || x.is_some()) && (coeff_y == 0.0 || y.is_some())
    };
    let finite = |v: f32| v.is_finite().then_some(v);
    let out_x = known(a, c)
        .then_some((a * px + c * py + e) as f32)
        .and_then(finite);
    let out_y = known(b, d)
        .then_some((b * px + d * py + f) as f32)
        .and_then(finite);
    (out_x, out_y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entries::FOLLOWED;
    use crate::test_pdf::pdf_of;
    use hayro::hayro_syntax::object::FromBytes;

    /// A 612x792 pt page's transform: PDF space, y up, to page points, y down.
    const UPRIGHT: Affine = Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, 792.0]);
    /// The same page with /Rotate 90 (hayro's transform for it): 792x612
    /// pt, PDF x down the page, PDF y across it.
    const ROTATED: Affine = Affine::new([0.0, 1.0, 1.0, 0.0, 0.0, 0.0]);

    fn areas_of(dict: &[u8]) -> Vec<(Point, Point)> {
        areas(&Dict::from_bytes(dict).unwrap())
    }

    /// A number too large for an f64: it reads as infinity.
    fn huge() -> String {
        format!("1{}", "0".repeat(400))
    }

    /// A PDF of one page and what it has besides its size, with `more`
    /// objects from 4 on.
    fn one_page(page: &str, more: &[&str]) -> Pdf {
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] {page} >>"),
        ];
        objects.extend(more.iter().map(|o| o.to_string()));
        pdf_of(&objects)
    }

    /// How far down the page each of its links goes.
    fn ys(pdf: &Pdf) -> Vec<Option<f32>> {
        let links = page_links(pdf, &page_index(pdf), 0);
        let y = |link: &Link| match link.target {
            LinkTarget::Internal(to) => to.y,
            _ => None,
        };
        links.iter().map(y).collect()
    }

    /// A link to `y` from the page's foot.
    fn link_to(y: u32) -> String {
        format!("<< /Subtype /Link /Rect [0 0 9 9] /Dest [3 0 R /FitH {y}] >>")
    }

    /// Where a link with the action `action` goes, in a PDF that has the
    /// object 4 besides.
    fn follows(action: &str, four: &str) -> Option<LinkTarget> {
        let annot = format!("<< /Subtype /Link /Rect [0 0 9 9] /A << {action} >> >>");
        let pdf = one_page(&format!("/Annots [{annot}]"), &[four]);
        let mut links = page_links(&pdf, &page_index(&pdf), 0);
        assert!(links.len() <= 1);
        links.pop().map(|link| link.target)
    }

    #[test]
    fn a_named_action_is_a_page_button_or_nothing() {
        for (name, step) in [
            ("/NextPage", Some(PageStep::Next)),
            ("/PrevPage", Some(PageStep::Previous)),
            ("/FirstPage", Some(PageStep::First)),
            ("/LastPage", Some(PageStep::Last)),
            ("4 0 R", Some(PageStep::Next)),
            ("/Print", None),
            ("/nextpage", None),
            ("(NextPage)", None),
            ("", None),
        ] {
            let to = follows(&format!("/S /Named /N {name}"), "/NextPage");
            assert_eq!(to, step.map(LinkTarget::Step), "{name}");
        }
    }

    #[test]
    fn a_link_to_another_file_has_its_name_as_the_pdf_gives_it() {
        for (spec, name) in [
            ("(other.pdf)", Some("other.pdf")),
            ("(../a/b.pdf)", Some("../a/b.pdf")),
            ("4 0 R", Some("four.pdf")),
            // UTF-8, UTF-16 and Latin-1.
            ("<C3A52E706466>", Some("å.pdf")),
            ("<FEFF00E5002E007000640066>", Some("å.pdf")),
            ("<E52E706466>", Some("å.pdf")),
            ("<< /F (a.pdf) >>", Some("a.pdf")),
            (
                "<< /F (a.pdf) /UF <FEFF00E5002E007000640066> >>",
                Some("å.pdf"),
            ),
            ("<< /F 4 0 R /UF /x >>", Some("four.pdf")),
            // An address on the web, not a file.
            ("<< /FS /URL /F (a.pdf) >>", None),
            ("<< /EF << /F 4 0 R >> >>", None),
            ("/other.pdf", None),
            ("()", None),
            ("", None),
        ] {
            let to = follows(&format!("/S /GoToR /D [0 /Fit] /F {spec}"), "(four.pdf)");
            let file = name.map(|name| LinkTarget::File {
                file: name.into(),
                place: Some(Target::Page(0)),
            });
            assert_eq!(to, file, "{spec}");
        }
    }

    #[test]
    fn a_link_to_a_file_with_an_endless_name_is_dropped() {
        let file = |spec: &str| match follows(&format!("/S /GoToR /F {spec}"), "null") {
            Some(LinkTarget::File { file, .. }) => Some(file.len()),
            _ => None,
        };
        let longest = "n".repeat(4096);
        assert_eq!(file(&format!("({longest})")), Some(4096));
        assert_eq!(file(&format!("({longest}n)")), None);
        assert_eq!(file(&format!("<< /UF ({longest}n) >>")), None);
        // Short in the PDF, and too long once decoded: Latin-1, UTF-16.
        assert_eq!(file(&format!("<{}>", "E5".repeat(2048))), Some(4096));
        assert_eq!(file(&format!("<{}>", "E5".repeat(2049))), None);
        assert_eq!(file(&format!("<FEFF{}>", "20AC".repeat(1365))), Some(4095));
        assert_eq!(file(&format!("<FEFF{}>", "20AC".repeat(1366))), None);
        // The other name will do.
        let both = format!("<< /UF ({longest}n) /F (a.pdf) >>");
        assert_eq!(file(&both), Some(5));
    }

    #[test]
    fn a_link_to_another_file_has_a_place_in_it_if_that_can_be_told() {
        let named = |name: &str| Some(Target::Named(name.into()));
        let longest = "n".repeat(MAX_PLACE_NAME);
        for (dest, place) in [
            ("[3 /Fit]", Some(Target::Page(3))),
            ("[3 /XYZ 72 600 null]", Some(Target::Page(3))),
            ("(sec.1)", named("sec.1")),
            ("/sec.1", named("sec.1")),
            ("<73C3A5>", named("så")),
            (&format!("({longest})"), named(&longest)),
            // These open the file all the same.
            (&format!("({longest}n)"), None),
            ("<73E5>", None),
            ("()", None),
            ("[-1 /Fit]", None),
            ("[3 0 R /Fit]", None),
            ("[]", None),
            ("null", None),
            ("", None),
        ] {
            let dest = format!("{}{dest}", if dest.is_empty() { "" } else { "/D " });
            let to = follows(&format!("/S /GoToR /F (a.pdf) {dest}"), "null");
            let file = LinkTarget::File {
                file: "a.pdf".into(),
                place,
            };
            assert_eq!(to, Some(file), "{dest}");
        }
    }

    #[test]
    fn other_actions_and_those_after_a_first_are_no_links() {
        let next = "/Next << /S /Named /N /NextPage >>";
        for action in [
            "/S /Launch /F (a.pdf)",
            "/S /Launch /Win << /F (a.exe) >>",
            "/S /GoToE /F (a.pdf) /D [0 /Fit]",
            "/S /JavaScript /JS (x)",
            "/S /Named /N /Print",
        ] {
            assert_eq!(
                follows(&format!("{action} {next}"), "null"),
                None,
                "{action}"
            );
        }
        let to = follows(
            "/S /Named /N /LastPage /Next << /S /URI /URI (https://example.org/) >>",
            "null",
        );
        assert_eq!(to, Some(LinkTarget::Step(PageStep::Last)));
    }

    #[test]
    fn an_annotation_that_cant_be_read_is_left_out_alone() {
        // Object 9 is missing, 4 is a text, 5 a link.
        let (a, b) = (link_to(700), link_to(600));
        for between in ["9 0 R", "4 0 R", "/x", "null", "9 0 R 4 0 R 12"] {
            let annots = format!("/Annots [{a} {between} 5 0 R {b}]");
            let pdf = one_page(&annots, &["(x)", &link_to(650)]);
            assert_eq!(
                ys(&pdf),
                [Some(92.0), Some(142.0), Some(192.0)],
                "{between}"
            );
        }
    }

    #[test]
    fn a_name_whose_place_cant_be_read_leaves_the_others() {
        let names = |entries: &str| {
            let mut objects = vec![
                format!(
                    "<< /Type /Catalog /Pages 2 0 R \
                     /Names << /Dests << /Names [{entries}] >> >> >>"
                ),
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>".to_string(),
            ];
            objects.push("(b)".to_string());
            pdf_of(&objects)
        };
        let place = "[3 0 R /FitH 700]";
        for entries in [
            format!("(a) 9 0 R (b) {place}"),
            format!("9 0 R {place} (b) {place}"),
            format!("(a) null 12 {place} 4 0 R {place}"),
        ] {
            let pdf = names(&entries);
            let to = named_destination(&pdf, &page_index(&pdf), b"b");
            assert_eq!(to.and_then(|to| to.y), Some(92.0), "{entries}");
        }
        let pdf = names(&format!("(a) 9 0 R (b) {place}"));
        assert_eq!(named_destination(&pdf, &page_index(&pdf), b"a"), None);
    }

    #[test]
    fn only_the_place_of_the_name_looked_up_is_read() {
        let names: String = (0..1000)
            .map(|n| format!("(n{n}) {} 0 R ", 4 + n))
            .collect();
        let mut objects = vec![
            format!(
                "<< /Type /Catalog /Pages 2 0 R \
                 /Names << /Dests << /Names [{names}] >> >> >>"
            ),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>".to_string(),
        ];
        objects.extend((0..1000).map(|_| "[3 0 R /FitH 700]".to_string()));
        let pdf = pdf_of(&objects);
        FOLLOWED.set(0);
        assert!(named_destination(&pdf, &page_index(&pdf), b"n999").is_some());
        assert_eq!(FOLLOWED.get(), 1);
    }

    #[test]
    fn an_object_an_array_refers_to_again_and_again_is_read_once() {
        let annots = format!("/Annots [{}]", "4 0 R 5 0 R 9 0 R ".repeat(1000));
        let pdf = one_page(&annots, &["(x)", "[1 2 3]"]);
        FOLLOWED.set(0);
        assert_eq!(ys(&pdf), []);
        assert_eq!(FOLLOWED.get(), 3);
    }

    #[test]
    fn a_destination_is_read_no_further_than_its_arguments() {
        // The left is in object 4; of the objects after it there is none.
        let more: String = (5..10_000).map(|n| format!("{n} 0 R ")).collect();
        let dest = format!("[3 0 R /FitR 4 0 R 20 30 700 {more}]");
        let annot = format!("<< /Subtype /Link /Rect [0 0 9 9] /Dest {dest} >>");
        let pdf = one_page(&format!("/Annots [{annot}]"), &["10"]);
        FOLLOWED.set(0);
        let links = page_links(&pdf, &page_index(&pdf), 0);
        let to = Destination {
            page: 0,
            x: Some(10.0),
            y: Some(92.0),
        };
        assert_eq!(links[0].target, LinkTarget::Internal(to));
        assert_eq!(FOLLOWED.get(), 1);
    }

    #[test]
    fn quad_points_with_a_non_number_fall_back_to_the_rect() {
        let a = areas_of(
            b"<< /QuadPoints [0 0 10 0 10 10 0 10 /x 0 20 0 20 10 0 10] /Rect [72 690 172 710] >>",
        );
        assert_eq!(a, vec![(Point::new(72.0, 690.0), Point::new(172.0, 710.0))]);
    }

    #[test]
    fn non_finite_quad_points_fall_back_to_the_rect() {
        let dict = format!(
            "<< /QuadPoints [0 0 {} 0 10 10 0 10] /Rect [72 690 172 710] >>",
            huge()
        );
        let a = areas_of(dict.as_bytes());
        assert_eq!(a, vec![(Point::new(72.0, 690.0), Point::new(172.0, 710.0))]);
    }

    #[test]
    fn a_rect_with_a_non_number_has_no_area() {
        assert!(areas_of(b"<< /Rect [72 /x 690 172 710] >>").is_empty());
    }

    #[test]
    fn a_non_finite_rect_has_no_area() {
        let dict = format!("<< /Rect [72 690 {} 710] >>", huge());
        assert!(areas_of(dict.as_bytes()).is_empty());
    }

    #[test]
    fn page_rect_of_a_non_finite_box_is_none() {
        let inf = f64::INFINITY;
        let rect = |min: Point, max: Point| page_rect(UPRIGHT, min, max, 612.0, 792.0);
        assert_eq!(rect(Point::new(-inf, 0.0), Point::new(10.0, 10.0)), None);
        assert_eq!(rect(Point::new(0.0, 0.0), Point::new(10.0, inf)), None);
        assert_eq!(
            rect(Point::new(f64::NAN, 0.0), Point::new(10.0, 10.0)),
            None
        );
        // On a /Rotate 90 page an infinite x meets a zero coefficient in
        // the transform: 0 × inf is NaN.
        let min = Point::new(-inf, 0.0);
        assert_eq!(
            page_rect(ROTATED, min, Point::new(10.0, 10.0), 792.0, 612.0),
            None
        );
    }

    #[test]
    fn page_rect_compares_and_subtracts_the_edges_in_f32() {
        // Apart in f64, the same f32: no width, as before the clipping
        // moved to f64.
        let r = page_rect(
            UPRIGHT,
            Point::new(100.0, 0.0),
            Point::new(100.0 + 1e-9, 10.0),
            612.0,
            792.0,
        );
        assert_eq!(r, None);
        // The width is the difference of the f32 edges, not the f32 of
        // the difference.
        let (l, rt) = (0.1_f64, 0.7_f64);
        let r = page_rect(
            UPRIGHT,
            Point::new(l, 0.0),
            Point::new(rt, 10.0),
            612.0,
            792.0,
        )
        .unwrap();
        assert_ne!((rt - l) as f32, rt as f32 - l as f32, "a telling case");
        assert_eq!(r.width, rt as f32 - l as f32);
    }

    #[test]
    fn quad_points_with_a_dangling_reference_fall_back_to_the_rect() {
        let a = areas_of(
            b"<< /QuadPoints [0 0 10 0 10 10 0 10 9 0 R 0 20 0 20 10 0 10] /Rect [72 690 172 710] >>",
        );
        assert_eq!(a, vec![(Point::new(72.0, 690.0), Point::new(172.0, 710.0))]);
    }

    #[test]
    fn page_rect_of_a_huge_finite_box_is_clipped_to_the_page() {
        let r = page_rect(
            UPRIGHT,
            Point::new(0.0, 0.0),
            Point::new(1e39, 1e39),
            612.0,
            792.0,
        );
        assert_eq!(
            r,
            Some(Rect {
                x: 0.0,
                y: 0.0,
                width: 612.0,
                height: 792.0
            })
        );
    }

    #[test]
    fn a_non_finite_destination_coordinate_is_dropped() {
        let inf = f64::INFINITY;
        assert_eq!(
            to_page(UPRIGHT, Some(inf), Some(100.0)),
            (None, Some(692.0))
        );
        assert_eq!(
            to_page(UPRIGHT, Some(72.0), Some(f64::NAN)),
            (Some(72.0), None)
        );
        // Finite in f64, but past what an f32 holds.
        assert_eq!(to_page(UPRIGHT, Some(72.0), Some(1e39)), (Some(72.0), None));
        assert_eq!(
            to_page(UPRIGHT, Some(1e39), Some(100.0)),
            (None, Some(692.0))
        );
    }

    #[test]
    fn a_non_finite_destination_coordinate_on_a_rotated_page_drops_the_one_it_feeds() {
        let inf = f64::INFINITY;
        // PDF x becomes the page's y, PDF y its x.
        assert_eq!(
            to_page(ROTATED, Some(inf), Some(100.0)),
            (Some(100.0), None)
        );
        assert_eq!(
            to_page(ROTATED, Some(72.0), Some(f64::NAN)),
            (None, Some(72.0))
        );
    }
}
