//! The table of contents: the EPUB 3 nav document, else the EPUB 2 NCX.
//! A document that can't be read gives an empty outline, never an error.

use roxmltree::{Document, Node};

use crate::{TocEntry, resolve};

/// How deep the table of contents nests; entries below are kept, flat,
/// as children of the deepest entry. Books nest a handful of levels; one
/// nested thousands deep would otherwise run the reader, and what builds
/// the outline from it, out of stack.
const MAX_DEPTH: usize = 256;

/// `doc_path`: where the document sits in the container; its hrefs are
/// resolved against it, a bare `#fragment` being a place in it.
pub(crate) fn from_nav(text: &str, doc_path: &str) -> Vec<TocEntry> {
    // A nav document is XHTML: HTML's named entities (`&nbsp;`) are
    // common, and it is read as leniently as a chapter.
    let text = noido_blocks::xhtml::replace_entities(text);
    noido_blocks::xhtml::read_leniently(text, |doc| nav_of(&doc, doc_path)).unwrap_or_default()
}

fn nav_of(doc: &Document, doc_path: &str) -> Vec<TocEntry> {
    let navs: Vec<Node> = doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "nav")
        .collect();
    // Whether `n`'s `attr` (`epub:type` or `role`) names any of `values`,
    // in any case: books write "TOC" too.
    let names = |n: &Node, attr: &str, values: &[&str]| {
        n.attributes().any(|a| {
            a.name() == attr
                && a.value()
                    .split_whitespace()
                    .any(|t| values.iter().any(|v| t.eq_ignore_ascii_case(v)))
        })
    };
    let typed = |n: &Node| {
        n.attributes()
            .any(|a| a.name() == "type" && !a.value().trim().is_empty())
    };
    // A nav marked as another list than the table of contents.
    let is_other = |n: &Node| {
        names(
            n,
            "type",
            &["landmarks", "page-list", "loi", "lot", "loa", "lov"],
        ) || names(n, "role", &["doc-pagelist"])
    };
    // The nav marked as the table of contents, by `epub:type`, else by
    // its ARIA role; else the first nav with no `epub:type`; else the
    // first whose `epub:type` is odd but not another list (books type
    // their contents "contents" or "bodymatter"). With none, the outline
    // is empty and the NCX, if there is one, is read instead.
    let Some(nav) = navs
        .iter()
        .find(|n| names(n, "type", &["toc"]))
        .or_else(|| navs.iter().find(|n| names(n, "role", &["doc-toc"])))
        .or_else(|| navs.iter().find(|n| !typed(n) && !is_other(n)))
        .or_else(|| navs.iter().find(|n| !is_other(n)))
    else {
        return Vec::new();
    };
    child(*nav, "ol").map_or_else(Vec::new, |ol| nav_list(ol, doc_path, 1))
}

pub(crate) fn from_ncx(text: &str, doc_path: &str) -> Vec<TocEntry> {
    noido_blocks::xhtml::read_leniently(text.to_owned(), |doc| ncx_of(&doc, doc_path))
        .unwrap_or_default()
}

fn ncx_of(doc: &Document, doc_path: &str) -> Vec<TocEntry> {
    let Some(map) = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "navMap")
    else {
        return Vec::new();
    };
    ncx_points(map, doc_path, 1)
}

/// The entries of `ol`, at `depth` (the top is 1).
fn nav_list(ol: Node, doc_path: &str, depth: usize) -> Vec<TocEntry> {
    let mut out = Vec::new();
    for li in children(ol, "li") {
        let Some(mut entry) = nav_entry(li, doc_path) else {
            continue;
        };
        if let Some(ol) = child(li, "ol") {
            entry.children = if depth < MAX_DEPTH {
                nav_list(ol, doc_path, depth + 1)
            } else {
                flat(
                    ol,
                    |ol| children(ol, "li").collect(),
                    |li| {
                        let entry = nav_entry(li, doc_path)?;
                        Some((entry, child(li, "ol")))
                    },
                )
            };
        }
        out.push(entry);
    }
    out
}

/// `li`'s entry, without its children; `None` when it has no label.
fn nav_entry(li: Node, doc_path: &str) -> Option<TocEntry> {
    let label = li
        .children()
        .find(|n| n.is_element() && matches!(n.tag_name().name(), "a" | "span"))?;
    let href = label
        .attribute("href")
        .filter(|_| label.tag_name().name() == "a")
        .map(|h| resolve(doc_path, h))
        .unwrap_or_default();
    Some(TocEntry {
        title: collapse(&label),
        href,
        children: Vec::new(),
    })
}

/// The entries of `parent`'s navPoints, at `depth` (the top is 1).
fn ncx_points(parent: Node, doc_path: &str, depth: usize) -> Vec<TocEntry> {
    children(parent, "navPoint")
        .map(|point| {
            let mut entry = ncx_entry(point, doc_path);
            entry.children = if depth < MAX_DEPTH {
                ncx_points(point, doc_path, depth + 1)
            } else {
                flat(
                    point,
                    |p| children(p, "navPoint").collect(),
                    |point| Some((ncx_entry(point, doc_path), Some(point))),
                )
            };
            entry
        })
        .collect()
}

/// `point`'s entry, without its children.
fn ncx_entry(point: Node, doc_path: &str) -> TocEntry {
    let title = child(point, "navLabel")
        .and_then(|l| child(l, "text"))
        .map(|t| collapse(&t))
        .unwrap_or_default();
    let href = child(point, "content")
        .and_then(|c| c.attribute("src"))
        .map(|s| resolve(doc_path, s))
        .unwrap_or_default();
    TocEntry {
        title,
        href,
        children: Vec::new(),
    }
}

/// Every entry below `parent`, in reading order, flat: a loop, not a
/// recursion, for nesting past [`MAX_DEPTH`]. `items` gives a node's
/// items; `entry` an item's entry and the node its own items are under,
/// or `None` for an item that is skipped with all below it.
fn flat<'a, 'i>(
    parent: Node<'a, 'i>,
    items: impl Fn(Node<'a, 'i>) -> Vec<Node<'a, 'i>>,
    entry: impl Fn(Node<'a, 'i>) -> Option<(TocEntry, Option<Node<'a, 'i>>)>,
) -> Vec<TocEntry> {
    let mut out = Vec::new();
    // Still to read, the next on top.
    let mut stack: Vec<Node> = items(parent).into_iter().rev().collect();
    while let Some(item) = stack.pop() {
        let Some((entry, below)) = entry(item) else {
            continue;
        };
        out.push(entry);
        if let Some(below) = below {
            stack.extend(items(below).into_iter().rev());
        }
    }
    out
}

fn collapse(node: &Node) -> String {
    let mut text = String::new();
    for t in node.descendants().filter(Node::is_text) {
        text.push_str(t.text().unwrap_or_default());
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn children<'a, 'i>(node: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children()
        .filter(move |n| n.is_element() && n.tag_name().name() == name)
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &'static str) -> Option<Node<'a, 'i>> {
    children(node, name).next()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `f` on a thread with a 2 MiB stack, the default for threads
    /// Rust starts, so a test doesn't depend on the runner's stack.
    fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(f)
            .unwrap()
            .join()
            .unwrap()
    }

    /// How deep `entries` nest, and every title in reading order.
    fn shape(entries: &[TocEntry]) -> (usize, Vec<String>) {
        let mut titles = Vec::new();
        let mut deepest = 0;
        let mut stack: Vec<(&TocEntry, usize)> = entries.iter().rev().map(|e| (e, 1)).collect();
        while let Some((entry, depth)) = stack.pop() {
            deepest = deepest.max(depth);
            titles.push(entry.title.clone());
            stack.extend(entry.children.iter().rev().map(|c| (c, depth + 1)));
        }
        (deepest, titles)
    }

    fn nav(n: usize) -> String {
        nav_without_label_at(n, None)
    }

    /// [`nav`], the item at `unlabeled` without a label.
    fn nav_without_label_at(n: usize, unlabeled: Option<usize>) -> String {
        let mut s = String::from(
            "<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><nav epub:type=\"toc\" \
             xmlns:epub=\"http://www.idpf.org/2007/ops\">",
        );
        for i in 0..n {
            if Some(i) == unlabeled {
                s.push_str("<ol><li>");
            } else {
                s.push_str(&format!("<ol><li><a href=\"c.xhtml#e{i}\">E{i}</a>"));
            }
        }
        s.push_str(&"</li></ol>".repeat(n));
        s.push_str("</nav></body></html>");
        s
    }

    fn ncx(n: usize) -> String {
        let mut s = String::from("<ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\"><navMap>");
        for i in 0..n {
            s.push_str(&format!(
                "<navPoint><navLabel><text>E{i}</text></navLabel><content src=\"c.xhtml#e{i}\"/>"
            ));
        }
        s.push_str(&"</navPoint>".repeat(n));
        s.push_str("</navMap></ncx>");
        s
    }

    fn titles(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("E{i}")).collect()
    }

    #[test]
    fn a_toc_nested_too_deep_is_flattened_and_keeps_every_entry() {
        let n = 10_000;
        let from_nav = on_small_stack(move || shape(&from_nav(&nav(n), "OPS/nav.xhtml")));
        assert_eq!(from_nav, (MAX_DEPTH + 1, titles(n)));
        let from_ncx = on_small_stack(move || shape(&from_ncx(&ncx(n), "OPS/toc.ncx")));
        assert_eq!(from_ncx, (MAX_DEPTH + 1, titles(n)));
    }

    #[test]
    fn past_the_limit_an_item_without_a_label_is_skipped_with_all_below_it() {
        let source = nav_without_label_at(10_000, Some(300));
        let shape = on_small_stack(move || shape(&from_nav(&source, "nav.xhtml")));
        assert_eq!(shape, (MAX_DEPTH + 1, titles(300)));
    }

    #[test]
    fn a_toc_as_deep_as_a_book_goes_nests_as_written() {
        assert_eq!(shape(&from_nav(&nav(20), "nav.xhtml")), (20, titles(20)));
        assert_eq!(shape(&from_ncx(&ncx(20), "toc.ncx")), (20, titles(20)));
        let deepest = &from_nav(&nav(3), "OPS/nav.xhtml")[0].children[0].children[0];
        assert_eq!(deepest.href, "OPS/c.xhtml#e2");
    }

    #[test]
    fn a_toc_with_a_bare_ampersand_is_read() {
        let nav = "<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><nav epub:type=\"toc\">\
                   <ol><li><a href=\"c.xhtml?a=1&b=2\">Salt & Pepper</a></li></ol>\
                   </nav></body></html>";
        let entries = from_nav(nav, "OPS/nav.xhtml");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].title, "Salt & Pepper");
        assert_eq!(entries[0].href, "OPS/c.xhtml?a=1&b=2");
        let ncx = "<ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\"><navMap><navPoint>\
                   <navLabel><text>Salt & Pepper</text></navLabel><content src=\"c.xhtml\"/>\
                   </navPoint></navMap></ncx>";
        assert_eq!(from_ncx(ncx, "OPS/toc.ncx")[0].title, "Salt & Pepper");
    }

    #[test]
    fn a_fragment_only_href_is_a_place_in_the_toc_document_itself() {
        let nav = "<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><nav epub:type=\"toc\">\
                   <ol><li><a href=\"#intro\">Intro</a></li></ol></nav></body></html>";
        assert_eq!(
            from_nav(nav, "OPS/nav.xhtml")[0].href,
            "OPS/nav.xhtml#intro"
        );
        let ncx = "<ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\"><navMap><navPoint>\
                   <navLabel><text>Intro</text></navLabel><content src=\"#intro\"/>\
                   </navPoint></navMap></ncx>";
        assert_eq!(from_ncx(ncx, "OPS/toc.ncx")[0].href, "OPS/toc.ncx#intro");
    }
}

#[cfg(test)]
mod which_nav {
    use super::*;

    fn titles(nav_xml: &str) -> Vec<String> {
        let doc = format!(
            "<html xmlns=\"http://www.w3.org/1999/xhtml\" \
             xmlns:epub=\"http://www.idpf.org/2007/ops\"><body>{nav_xml}</body></html>"
        );
        from_nav(&doc, "OPS/nav.xhtml")
            .into_iter()
            .map(|e| e.title)
            .collect()
    }

    fn nav(attrs: &str, title: &str) -> String {
        format!("<nav {attrs}><ol><li><a href=\"c.xhtml\">{title}</a></li></ol></nav>")
    }

    #[test]
    fn without_a_toc_nav_landmarks_and_page_list_are_passed_over() {
        let landmarks = nav("epub:type=\"landmarks\"", "Landmarks");
        let pages = nav("epub:type=\"page-list\"", "Pages");
        let plain = nav("", "Contents");
        assert_eq!(titles(&format!("{landmarks}{pages}{plain}")), ["Contents"]);
    }

    #[test]
    fn a_nav_with_role_doc_toc_is_the_toc() {
        let plain = nav("", "Other");
        let toc = nav("role=\"doc-toc\"", "Contents");
        assert_eq!(titles(&format!("{plain}{toc}")), ["Contents"]);
    }

    #[test]
    fn an_epub_type_toc_goes_before_role_doc_toc() {
        let role = nav("role=\"doc-toc\"", "Role");
        let typed = nav("epub:type=\"toc\"", "Typed");
        assert_eq!(titles(&format!("{role}{typed}")), ["Typed"]);
    }

    #[test]
    fn only_landmarks_and_page_list_give_no_toc() {
        let landmarks = nav("epub:type=\"landmarks\"", "Landmarks");
        let pages = nav("role=\"doc-pagelist\"", "Pages");
        assert!(titles(&format!("{landmarks}{pages}")).is_empty());
    }

    #[test]
    fn without_a_toc_nav_a_list_of_illustrations_is_passed_over() {
        let loi = nav("epub:type=\"loi\"", "Figure 1");
        let plain = nav("", "Contents");
        assert_eq!(titles(&format!("{loi}{plain}")), ["Contents"]);
    }

    #[test]
    fn without_a_toc_nav_an_oddly_typed_contents_nav_still_counts() {
        let landmarks = nav("epub:type=\"landmarks\"", "Landmarks");
        let contents = nav("epub:type=\"contents\"", "Contents");
        assert_eq!(titles(&format!("{landmarks}{contents}")), ["Contents"]);
        let loi = nav("epub:type=\"loi\"", "Figure 1");
        let body = nav("epub:type=\"bodymatter\"", "Chapters");
        assert_eq!(titles(&format!("{loi}{body}")), ["Chapters"]);
    }

    #[test]
    fn an_untyped_nav_goes_before_an_oddly_typed_one() {
        let odd = nav("epub:type=\"frontmatter\"", "Odd");
        let plain = nav("", "Contents");
        assert_eq!(titles(&format!("{odd}{plain}")), ["Contents"]);
    }

    #[test]
    fn epub_type_toc_is_matched_in_any_case() {
        for toc in ["TOC", "Toc"] {
            let plain = nav("", "Other");
            let typed = nav(&format!("epub:type=\"{toc}\""), "Contents");
            assert_eq!(titles(&format!("{plain}{typed}")), ["Contents"], "{toc}");
        }
    }

    #[test]
    fn only_lists_of_illustrations_tables_audio_or_video_give_no_toc() {
        for kind in ["loi", "lot", "loa", "lov"] {
            let list = nav(&format!("epub:type=\"{kind}\""), "Item 1");
            assert!(titles(&list).is_empty(), "{kind}");
        }
    }
}
