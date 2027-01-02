//! A markdown file typeset: its pages, their glyphs, where the text came from.

use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;

use hypher::Lang;
use noido_blocks::markdown::parse;
use noido_blocks::{Side, Text, Tree};
use noido_core::Typography;
use noido_engine::{Glyph, Location, LocationMap, PdfBytes, Run};
use noido_epub::{Epub, PartKind};
use noido_text::{PageText, is_on_page};
use unicode_normalization::UnicodeNormalization;

use crate::draw::{Outlines, PageInk};
use crate::folio;
use crate::glyphs::PageGlyphs;
use crate::house::Style;
use crate::images::{ImageId, Images, fit, natural};
use crate::lines::{IMAGE_TEXT, SetGlyph, SetLine, Shaper, image_line, shift};
use crate::links::{Marks, epub_marks, marks};
use crate::local::local_path;
use crate::pages::{Flow, GIVEN, OPENING, Placed, most_after, paginate, room_over};
use crate::paragraphs::{Notes, Para, Role, front_matter, paragraphs, place_only};
use crate::runs::runs;
use crate::tables::{
    self, Fit, Placement, SetTable, book_size, placement, set_table, spacing, wants,
};

/// Where a glyph's box reaches above and below its baseline, in ems: the
/// PDF engine's.
pub(crate) const ASCENT: f32 = 0.8;
pub(crate) const DESCENT: f32 = 0.2;

/// A typeset file: the glyphs of each page, and the map from their
/// characters to the source.
pub struct Book {
    style: Style,
    pages: Vec<PageGlyphs>,
    map: LocationMap,
    pub(crate) marks: Marks,
    /// What to draw on each page.
    pub(crate) ink: Vec<PageInk>,
    /// Glyph outlines, drawn once and kept.
    pub(crate) outlines: Outlines,
    /// The images the pages show, to draw from.
    pub(crate) images: Images,
    /// [`Shaper::reordered`].
    pub(crate) reordered: bool,
    /// [`Shaper::broken_again`].
    pub(crate) broken_again: bool,
    /// [`Shaper::code_in_block`].
    pub(crate) code_in_block: bool,
    /// Whether [`SetTable::first_row_anew`] is true of any of its tables.
    pub(crate) first_row_anew: bool,
}

/// A figure is not made less tall than this for the headings over it: a
/// quarter of the text block. Its caption alone never takes it below half
/// of that block, less the space around it.
fn smallest_figure(style: &Style) -> f32 {
    style.column() / 4.0
}

/// What a character is drawn for if it has no source of its own.
#[derive(Clone, Copy, PartialEq)]
enum DrawnFor {
    /// Nothing in the source: a marker, a hyphen the layout added.
    Nothing,
    /// What comes before it in the text: the rest of an image's text.
    Before,
    /// An image without a place in the source that starts a paragraph or a
    /// cell: nothing before it is of the same text.
    Start,
}

/// What a page is made of while it is built.
#[derive(Default)]
struct Page {
    glyphs: PageGlyphs,
    /// Per glyph, the source character of each of its characters
    /// (empty for a glyph without text).
    sources: Vec<Vec<Option<usize>>>,
    /// Per glyph, the top and bottom of its line.
    spans: Vec<(f32, f32)>,
    /// Per glyph, the source character an image stands at (an image has
    /// no characters of its own); `None` for other glyphs.
    points: Vec<Option<usize>>,
    drawn_for: Vec<DrawnFor>,
    ink: PageInk,
}

impl Page {
    /// Adds the line of `para` that `at` places. `sourced`: its text is in
    /// the source, which drawn text and a repeated header are not.
    fn add_line(
        &mut self,
        style: &Style,
        para: &Para,
        line: &SetLine,
        at: &Placed,
        sourced: bool,
        turned: bool,
    ) {
        let text = &para.text;
        self.glyphs.add_line(style, line, at.y, turned);
        if turned {
            self.ink.add_line_turned(style, line, at.y);
        } else {
            self.ink.add_line(style, line, at.y);
        }
        // An empty paragraph with a place in the source (an empty
        // list item's) is a run of no characters there, at its first
        // glyph: its marker.
        let empty = place_only(text).filter(|_| at.line == 0).and_then(|place| {
            let first = line.glyphs.iter().position(|g| !g.text.is_empty())?;
            Some((first, place))
        });
        // A figure is a run of no characters at its place; an image
        // in a line has no place of its own, as its stand-in had not.
        let figure = matches!(para.role, Role::Figure { .. });
        let earlier = self.sources.len();
        // A marker is before the text of the first line.
        let mut in_text = at.line > 0;
        for (i, g) in line.glyphs.iter().enumerate() {
            self.sources.push(if g.text.is_empty() {
                Vec::new()
            } else if sourced {
                glyph_chars(text, g)
            } else {
                unsourced(g)
            });
            in_text |= g.drawn.is_some() || empty.is_some_and(|(first, _)| first <= i);
            let hyphen = g.drawn.is_none() && g.text == *"\u{ad}";
            let placeless = || !figure && self.sources[earlier + i].iter().all(Option::is_none);
            self.drawn_for.push(if !sourced || !in_text || hyphen {
                DrawnFor::Nothing
            } else if g.drawn().is_some_and(|d| starts_text(para, d.start)) && placeless() {
                DrawnFor::Start
            } else {
                DrawnFor::Before
            });
            // A turned page's lines all span its text block.
            self.spans.push(if turned {
                (style.top, style.top + style.column())
            } else {
                (at.y, at.y + line.height)
            });
            self.points.push(match (&g.image, g.drawn()) {
                (Some(_), Some(range)) if sourced && figure => Some(text.source_of(range.start)),
                _ if sourced => empty.filter(|(first, _)| *first == i).map(|(_, p)| p),
                _ => None,
            });
        }
    }
}

/// What one part holds for setting.
pub(crate) enum Content<'a> {
    /// A part's blocks; for an EPUB's part, its path in the archive, which
    /// its images are found from. A markdown file's are local files.
    Blocks(&'a Tree, Option<&'a str>),
    /// Paragraphs drawn without source (a title page, a notice).
    Drawn(Vec<Para>),
    /// A cover: its image and the size it is drawn, centred on the paper.
    Cover(ImageId, (f32, f32)),
}

/// One part as it was set: its paragraphs and lines, and where each
/// line went (pages counted from the book's first).
pub(crate) struct SetPart {
    pub paras: Vec<Para>,
    pub set: Vec<Vec<SetLine>>,
    pub placed: Vec<Placed>,
    /// Per paragraph: set on a turned page.
    pub turned: Vec<bool>,
}

/// A book set part by part, joined.
pub(crate) struct SetBook {
    style: Style,
    pages: Vec<PageGlyphs>,
    map: LocationMap,
    ink: Vec<PageInk>,
    reordered: bool,
    broken_again: bool,
    code_in_block: bool,
    first_row_anew: bool,
    pub parts: Vec<SetPart>,
}

/// A markdown file typeset, its images shown as their alt text.
pub fn typeset(source: &str) -> Book {
    typeset_markdown(source, Images::none())
}

/// A markdown file typeset by `typography`, its images shown as their alt
/// text.
pub fn typeset_with(source: &str, typography: &Typography) -> Book {
    typeset_styled(source, Images::none(), &typography.into())
}

/// A markdown file in `folder` typeset, with the images it names there or
/// from there.
pub fn typeset_in(source: &str, folder: &Path) -> Book {
    typeset_markdown(source, Images::in_folder(folder.to_path_buf()))
}

pub(crate) fn typeset_markdown(source: &str, images: Images) -> Book {
    typeset_styled(source, images, &Style::pocketbook())
}

pub(crate) fn typeset_styled(source: &str, mut images: Images, style: &Style) -> Book {
    let tree = parse(source);
    let front = front_matter(&tree, source);
    let lang = language(front.lang.as_deref());
    let set = set_parts(style, &[Content::Blocks(&tree, None)], lang, &mut images);
    images.laid_out();
    let part = &set.parts[0];
    let marks = marks(
        style,
        &part.paras,
        &part.set,
        &part.placed,
        &part.turned,
        set.pages.len(),
        &front,
    );
    Book {
        style: set.style,
        pages: set.pages,
        map: set.map,
        marks,
        ink: set.ink,
        outlines: Outlines::default(),
        images,
        reordered: set.reordered,
        broken_again: set.broken_again,
        code_in_block: set.code_in_block,
        first_row_anew: set.first_row_anew,
    }
}

/// An EPUB typeset: each spine item a part, the cover its image (a title
/// page when it has none to draw), an image in the spine a page of its
/// own, an unreadable item a notice; links and outline resolved through
/// ids and the table of contents.
pub fn typeset_epub(epub: &Epub, bytes: PdfBytes) -> Book {
    typeset_epub_styled(epub, bytes, &Style::pocketbook())
}

pub(crate) fn typeset_epub_styled(epub: &Epub, bytes: PdfBytes, style: &Style) -> Book {
    let mut images = Images::of_epub(bytes);
    let notice = || {
        Content::Drawn(vec![drawn(
            Role::Body { indent: false },
            "This chapter could not be read.",
        )])
    };
    let contents: Vec<Content> = epub
        .parts
        .iter()
        .map(|part| match &part.kind {
            PartKind::Text(x) => Content::Blocks(&x.tree, Some(&part.path)),
            PartKind::Cover { images: paths } => paths
                .iter()
                .find_map(|path| sized(&mut images, path))
                .map_or_else(
                    || Content::Drawn(title_page(epub)),
                    |(id, natural)| {
                        Content::Cover(
                            id,
                            fit(natural, (style.paper.width, style.paper.height), true),
                        )
                    },
                ),
            PartKind::Image => {
                sized(&mut images, &part.path).map_or_else(notice, |(id, natural)| {
                    let (width, height) = fit(natural, (style.measure, style.column()), false);
                    Content::Drawn(vec![drawn(
                        Role::Figure {
                            image: id,
                            width,
                            height,
                            heading: None,
                        },
                        "",
                    )])
                })
            }
            PartKind::Unreadable => notice(),
        })
        .collect();
    let set = set_parts(style, &contents, epub_language(epub), &mut images);
    let marks = epub_marks(style, epub, &set.parts, &set.map, set.pages.len());
    Book {
        style: set.style,
        pages: set.pages,
        map: set.map,
        marks,
        ink: set.ink,
        outlines: Outlines::default(),
        images,
        reordered: set.reordered,
        broken_again: set.broken_again,
        code_in_block: set.code_in_block,
        first_row_anew: set.first_row_anew,
    }
}

/// The image at `path` and its natural size in points.
fn sized(images: &mut Images, path: &str) -> Option<(ImageId, (f32, f32))> {
    let (id, px) = images.size(path)?;
    Some((id, natural(px, None, None)?))
}

/// A paragraph drawn without source.
pub(crate) fn drawn(role: Role, string: &str) -> Para {
    Para {
        role,
        text: Text {
            string: string.to_string(),
            styles: vec![],
            segments: vec![],
        },
        prefix: None,
        markers: Vec::new(),
        inset: 0.0,
        inset_right: 0.0,
        new_page: false,
        quote_edge: false,
        gap: false,
        align: Side::Start,
        hang: 0.0,
        note: None,
        heading: None,
        images: Vec::new(),
    }
}

/// The title as a level-1 heading (else the first file's name), the
/// authors below it.
fn title_page(epub: &Epub) -> Vec<Para> {
    let title = epub.meta.title.clone().unwrap_or_else(|| {
        let name = epub.parts.first().map_or("", |p| p.path.as_str());
        let name = name.rsplit('/').next().unwrap_or(name);
        name.rsplit_once('.')
            .map_or(name, |(stem, _)| stem)
            .to_string()
    });
    let mut paras = vec![drawn(Role::Heading(1), &title)];
    if !epub.meta.creators.is_empty() {
        paras.push(drawn(
            Role::Body { indent: false },
            &epub.meta.creators.join(", "),
        ));
    }
    paras
}

/// The package's language; English when it has none.
fn epub_language(epub: &Epub) -> Lang {
    language(epub.meta.language.as_deref())
}

/// Sets each part alone, each starting on a new page, its runs in its
/// own part number; joins them into one book.
pub(crate) fn set_parts(
    style: &Style,
    parts: &[Content],
    lang: Lang,
    images: &mut Images,
) -> SetBook {
    let mut shaper = Shaper::with_style(*style);
    let mut glyph_pages: Vec<PageGlyphs> = Vec::new();
    let mut map_pages: Vec<Vec<(usize, Run)>> = Vec::new();
    let mut ink_pages: Vec<PageInk> = Vec::new();
    let mut out = Vec::with_capacity(parts.len());
    // Every part's paragraphs first: the book's tables share one size.
    let mut prepared: Vec<Option<(Vec<Para>, Notes, bool)>> = Vec::with_capacity(parts.len());
    for content in parts {
        prepared.push(match content {
            Content::Blocks(tree, part) => {
                let (paras, notes) = paragraphs(
                    tree,
                    &mut |src, width, height| {
                        let path = match part {
                            Some(part) => {
                                let src = src.split('#').next().unwrap_or_default();
                                noido_epub::resolve(part, src)
                            }
                            None => local_path(src)?,
                        };
                        let (id, px) = images.size(&path)?;
                        Some((id, natural(px, width, height)?))
                    },
                    &mut shaper,
                );
                Some((paras, notes, false))
            }
            Content::Drawn(paras) => Some((paras.clone(), Notes(HashMap::new()), true)),
            Content::Cover(..) => None,
        });
    }
    let mut fits: Vec<Fit> = Vec::new();
    for (paras, notes, _) in prepared.iter().flatten() {
        for (i, para) in paras.iter().enumerate() {
            if !matches!(para.role, Role::Table(_)) {
                continue;
            }
            let want = wants(&mut shaper, para, notes, lang);
            fits.push(tables::fit(
                style,
                &want,
                para.room(style.measure),
                style.column() - turned_inset(paras, i),
            ));
        }
    }
    let tables_size = book_size(style, &fits);
    let mut fits = fits.into_iter();
    let mut first_row_anew = false;
    for (number, content) in parts.iter().enumerate() {
        if let Content::Cover(id, (width, height)) = content {
            // One page, the image centred on the paper, by the same
            // rectangle the glyph and the ink are made of.
            let (top, x) = (
                (style.paper.height - height) / 2.0,
                (style.paper.width - width) / 2.0 - style.left,
            );
            let line = image_line(*id, x, (*width, *height), IMAGE_TEXT.to_string(), None);
            let mut page = Page::default();
            page.glyphs.add_line(style, &line, top, false);
            page.sources.extend(line.glyphs.iter().map(unsourced));
            page.spans.push((top, top + height));
            page.points.push(None);
            page.drawn_for.push(DrawnFor::Nothing);
            page.ink.add_line(style, &line, top);
            // A place for the part all the same, as a title page has.
            map_pages.push(vec![(
                0,
                Run {
                    start: Location {
                        part: number,
                        char: 0,
                    },
                    chars: 0,
                    drawn: IMAGE_TEXT.len(),
                    top,
                    bottom: top + height,
                },
            )]);
            glyph_pages.push(page.glyphs);
            ink_pages.push(page.ink);
            out.push(SetPart {
                paras: Vec::new(),
                set: Vec::new(),
                placed: Vec::new(),
                turned: Vec::new(),
            });
            continue;
        }
        let (mut paras, notes, drawn) = prepared[number]
            .take()
            .expect("every part but a cover is prepared");
        let mut tables: Vec<Option<OnPage>> = paras
            .iter()
            .enumerate()
            .map(|(i, para)| {
                matches!(para.role, Role::Table(_)).then(|| {
                    let place = placement(style, fits.next().unwrap_or_default(), tables_size);
                    let inset = turned_inset(&paras, i);
                    laid_out(&mut shaper, para, &notes, lang, place, inset, (0.0, 0.0))
                })
            })
            .collect();
        let mut set: Vec<Vec<SetLine>> = paras
            .iter()
            .zip(&tables)
            .map(|(para, table)| {
                if let Some(t) = table {
                    return t.table.lines.clone();
                }
                let mut lines = shaper.set(para, &notes, lang);
                if lines.is_empty() {
                    // A blank line, so the paragraph (a rule) keeps its place.
                    lines.push(SetLine {
                        height: style.leading,
                        ..SetLine::default()
                    });
                }
                lines
            })
            .collect();
        // A table's caption: as wide as the table (half the width it was
        // set in at least), centred on it; all of that width, if it is too
        // long so.
        let ties = ties(&paras, |owner, run, used| {
            let Some(t) = &tables[owner] else {
                let lines = set[run].iter().map(Vec::len).sum();
                return (used + lines <= style.lines / 2).then_some(lines);
            };
            let most = (t.frame(style) / 2.0 / style.leading) as usize;
            let (mut left, mut avail) = t.room;
            // Clear of its marker, also under a table outside the list.
            for para in paras[run.clone()].iter().filter(|p| !p.markers.is_empty()) {
                let inset = (para.inset - left).max(0.0);
                (left, avail) = (left + inset, avail - inset);
            }
            let own = t.table.width.max(avail / 2.0).min(avail);
            for width in [own, avail] {
                // Not `clamp`: rounded, the most can be a hair under the
                // least, and `clamp` panics on that.
                let x = (t.table.x + (t.table.width - width) / 2.0)
                    .min(left + avail - width)
                    .max(left);
                let fitted: Vec<Vec<SetLine>> = paras[run.clone()]
                    .iter()
                    .map(|para| shaper.set_within(para, &notes, lang, x, width))
                    .collect();
                let lines = fitted.iter().map(Vec::len).sum();
                if used + lines <= most {
                    set.splice(run, fitted);
                    return Some(lines);
                }
            }
            None
        });
        // The first and last rows leave room for the captions and the
        // headings, if any.
        for (i, para) in paras.iter().enumerate() {
            let Some(table) = &tables[i] else {
                continue;
            };
            let place = table.place;
            let captions = captions_room(style, &paras, &set, &ties, i, table);
            if captions != (0.0, 0.0) {
                let inset = turned_inset(&paras, i);
                let table = laid_out(&mut shaper, para, &notes, lang, place, inset, captions);
                set[i] = table.table.lines.clone();
                tables[i] = Some(table);
            }
        }
        // As they are in the end: some had more room before their captions
        // were set.
        first_row_anew |= tables.iter().flatten().any(|t| t.table.first_row_anew);
        for (i, tie) in ties.iter().enumerate() {
            let Some(lines) = tie.captioned else { continue };
            let Role::Figure { height, .. } = paras[i].role else {
                continue;
            };
            // Room for the figure, its space and its caption, and for the
            // headings that keep them, those that leave it its size.
            let room = (style.lines - lines - 1) as f32 * style.leading;
            let most = room - height.min(smallest_figure(style));
            let room = room - headings_before(style, &paras, &set, &ties, i, most);
            if let Role::Figure { width, height, .. } = &mut paras[i].role
                && *height > room
            {
                *width *= room / *height;
                *height = room;
                set[i] = shaper.set(&paras[i], &notes, lang);
            }
        }
        let mut flows: Vec<Flow> = (0..paras.len())
            .map(|i| {
                let mut f = flow(style, &paras[i], &set[i], ties[i], tables[i].as_ref());
                // A caption goes where its table goes.
                f.turned |= ties[i]
                    .owner
                    .and_then(|o| tables[o].as_ref())
                    .is_some_and(|t| t.turned);
                f
            })
            .collect();
        space_quotes(style, &paras, &ties, &mut flows);
        let (units, count) = paginate(
            &flows,
            style.top,
            style.column(),
            style.measure,
            style.leading,
        );
        let mut rules: Vec<Rule> = Vec::new();
        let mut placed = expand(style, &units, &tables, &mut rules);

        let mut inks: Vec<PageInk> = (0..count).map(|_| PageInk::default()).collect();
        for r in &rules {
            if r.turned {
                inks[r.page].add_rule_turned(style, r.x0, r.x1, r.y, r.thick);
            } else {
                inks[r.page].add_rule(style, r.x0, r.x1, r.y, r.thick);
            }
        }
        let first_page = glyph_pages.len();
        let mut part_runs: Vec<Vec<(usize, Run)>> = Vec::with_capacity(count);
        // A page at a time: the places in the source take more room than
        // the page they become. The lines are placed in the order of the
        // pages.
        let mut lines = placed.iter().peekable();
        for (n, ink) in inks.into_iter().enumerate() {
            let mut page = Page {
                ink,
                ..Page::default()
            };
            while let Some(at) = lines.next_if(|at| at.page == n) {
                let line = &set[at.flow][at.line];
                let sourced = !drawn && !at.repeat;
                let turned = flows[at.flow].turned;
                page.add_line(style, &paras[at.flow], line, at, sourced, turned);
            }
            part_runs.push(page_runs(style, &page, number));
            page.glyphs.shrink();
            glyph_pages.push(page.glyphs);
            ink_pages.push(page.ink);
        }
        debug_assert!(lines.next().is_none(), "a line before the page it is on");
        if part_runs.iter().all(|runs| runs.is_empty()) {
            // A place for the part all the same, at its first line.
            let (top, bottom) = placed
                .iter()
                .find(|at| at.page == 0)
                .map_or((style.top, style.top + style.leading), |at| {
                    (at.y, at.y + set[at.flow][at.line].height)
                });
            part_runs[0].push((
                0,
                Run {
                    start: Location {
                        part: number,
                        char: 0,
                    },
                    chars: 0,
                    drawn: 0,
                    top,
                    bottom,
                },
            ));
        }
        map_pages.extend(part_runs);
        // Links and marks are of the text: a repeated header has none.
        placed.retain(|at| !at.repeat);
        for at in &mut placed {
            at.page += first_page;
        }
        let turned = flows.iter().map(|f| f.turned).collect();
        out.push(SetPart {
            paras,
            set,
            placed,
            turned,
        });
    }
    for (page, ink) in ink_pages.iter_mut().enumerate() {
        // Counted from the book's first page, as the window counts them.
        folio::add(ink, page + 1, &mut shaper);
        ink.shrink();
    }
    SetBook {
        style: *style,
        pages: glyph_pages,
        map: LocationMap::from_placed(map_pages),
        ink: ink_pages,
        reordered: shaper.reordered(),
        broken_again: shaper.broken_again(),
        code_in_block: shaper.code_in_block(),
        first_row_anew,
        parts: out,
    }
}

/// A table laid out for its page: upright in the measure (less its
/// inset) or turned on a page of its own.
#[derive(Clone)]
struct OnPage {
    table: SetTable,
    place: Placement,
    turned: bool,
    /// The left and width of the room it was set in: its x is from the
    /// measure's left (upright) or the turned frame's.
    room: (f32, f32),
    /// Where the item's markers hang when it opens a list item: they are
    /// the table's first line, in this unit, this far below its top. The
    /// units don't list it.
    markers: Option<(usize, f32)>,
}

impl OnPage {
    fn frame(&self, style: &Style) -> f32 {
        frame(style, self.turned)
    }
}

/// The height of the pages a table is on: the text block's, or, turned,
/// the measure.
fn frame(style: &Style, turned: bool) -> f32 {
    if turned {
        style.measure
    } else {
        style.column()
    }
}

/// How far in table `i` is set when it is turned: as its item's text, if a
/// marker hangs beside it or beside the captions over it; else it has the
/// whole page.
fn turned_inset(paras: &[Para], i: usize) -> f32 {
    let over = paras[..i].iter().rev();
    let hung = std::iter::once(&paras[i])
        .chain(over.take_while(|p| is_caption(&p.role)))
        .any(|p| !p.markers.is_empty());
    if hung { paras[i].inset } else { 0.0 }
}

/// `turned_inset`: its inset if it is turned. `captions`: the room those
/// over and under it take.
fn laid_out(
    shaper: &mut Shaper,
    para: &Para,
    notes: &Notes,
    lang: Lang,
    place: Placement,
    turned_inset: f32,
    captions: (f32, f32),
) -> OnPage {
    let turned = !matches!(
        place,
        Placement::Upright(_) | Placement::Squeezed { turned: false, .. }
    );
    let style = *shaper.style();
    let (left, avail) = if turned {
        (turned_inset, style.column() - turned_inset)
    } else {
        (para.inset, para.room(style.measure))
    };
    let height = frame(&style, turned);
    let mut table = set_table(shaper, para, notes, lang, place, avail, height, captions);
    if left > 0.0 {
        for line in &mut table.lines {
            shift(line, left);
        }
        table.x += left;
    }
    let markers = hang_markers(&style, &mut table, para, shaper.markers(para, lang));
    OnPage {
        table,
        place,
        turned,
        room: (left, avail),
        markers,
    }
}

/// Puts a list item's `markers` before the lines of the `table` that `para`
/// is, as a line of their own, on the baseline of its first; the unit they
/// go in, and how far below its top.
fn hang_markers(
    style: &Style,
    table: &mut SetTable,
    para: &Para,
    markers: Vec<SetGlyph>,
) -> Option<(usize, f32)> {
    // A table without lines is not drawn.
    let first = table.lines.first().filter(|_| !markers.is_empty())?;
    let s = spacing(style, table.size);
    let line = SetLine {
        glyphs: markers,
        height: first.height,
        ascent: first.ascent,
        ..SetLine::default()
    };
    table.lines.insert(0, line);
    for (line, _) in table.units.iter_mut().flat_map(|u| &mut u.lines) {
        *line += 1;
    }
    let header = matches!(&para.role, Role::Table(spec) if spec.head);
    Some(if header {
        (0, s.top_rule + s.after_top)
    } else {
        // The first row, after the top rule's unit.
        (table.head_units, s.pad)
    })
}

/// A table's rule: across `x0..x1` (from the measure's left), its top at
/// `y`, on `page`; in the turned frame when `turned`.
struct Rule {
    page: usize,
    x0: f32,
    x1: f32,
    y: f32,
    thick: f32,
    turned: bool,
}

#[cfg(test)]
thread_local! {
    /// How many units `expand` looked at past the one it was placing, to
    /// bound the work in tests.
    static LOOKED_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The lines of the units `paginate` placed: a table's unit becomes its
/// lines and its rules; a table broken at a page's foot gets a light
/// rule under its last unit there.
fn expand(
    style: &Style,
    units: &[Placed],
    tables: &[Option<OnPage>],
    rules: &mut Vec<Rule>,
) -> Vec<Placed> {
    let mut out = Vec::with_capacity(units.len());
    for (n, at) in units.iter().enumerate() {
        let Some(t) = &tables[at.flow] else {
            out.push(Placed { ..*at });
            continue;
        };
        let table = &t.table;
        let unit = &table.units[at.line];
        let (x0, x1) = (table.x, table.x + table.width);
        // Not beside a header repeated.
        let markers = t.markers.filter(|m| m.0 == at.line && !at.repeat);
        let markers = markers.map(|(_, dy)| (0, dy));
        for (line, dy) in markers.into_iter().chain(unit.lines.iter().copied()) {
            out.push(Placed {
                line,
                y: at.y + dy,
                ..*at
            });
        }
        let rule = |y: f32, thick: f32| Rule {
            page: at.page,
            x0,
            x1,
            y,
            thick,
            turned: t.turned,
        };
        for &(dy, thick) in &unit.rules {
            rules.push(rule(at.y + dy, thick));
        }
        // Under a header there is a rule already.
        let broken = !at.repeat
            && at.line + 1 != table.head_units
            && units[n + 1..]
                .iter()
                .inspect(|_| {
                    #[cfg(test)]
                    LOOKED_AT.set(LOOKED_AT.get() + 1);
                })
                .take_while(|p| p.flow == at.flow)
                .find(|p| !p.repeat)
                .is_some_and(|p| p.page > at.page);
        if broken {
            let s = spacing(style, table.size);
            let y = at.y + unit.height + s.before_bottom - s.pad;
            rules.push(rule(y, s.mid_rule));
        }
    }
    out
}

#[cfg(test)]
thread_local! {
    /// The most glyphs whose places in the source were held at a time.
    static HELD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The runs of a page, read off the characters `PageText` makes of its
/// glyphs, so that the two agree by construction: each character takes
/// the next source of the glyph it came from. A character `PageText`
/// inserted has none, nor has one past the end of its glyph's sources
/// (a mark it joined into the previous glyph leaves that one with more
/// characters than were counted).
///
/// The glyphs are those the window shows (`is_on_page`), the same set it makes
/// its `PageText` of, so that they agree even if something overflows.
fn page_runs(style: &Style, page: &Page, part: usize) -> Vec<(usize, Run)> {
    #[cfg(test)]
    HELD.set(HELD.get().max(page.sources.len()));
    let paper = &style.paper;
    let (shown, glyphs): (Vec<usize>, Vec<Glyph>) = (page.glyphs.glyphs(style).into_iter())
        .enumerate()
        .filter(|(_, g)| is_on_page(g, paper.width, paper.height))
        .unzip();
    let text = PageText::new(glyphs);
    let mut next = vec![0; page.sources.len()];
    let mut out = Vec::new();
    // The characters without a source that are drawn for what the last run
    // before them is; and whether one there may be.
    let mut more = Vec::new();
    let mut after_source = false;
    let mut line: Vec<Option<usize>> = Vec::new();
    let mut first = 0;
    let mut span = (0.0, 0.0);
    for c in 0..text.char_count() {
        if c > 0 && text.line_of(c) != text.line_of(c - 1) {
            flush(&mut out, &line, first, span, part);
            first = c;
            line.clear();
        }
        let source = text.glyph_of(c).map(|g| shown[g]).and_then(|g| {
            span = page.spans[g];
            if let Some(char) = page.points[g].filter(|_| next[g] == 0) {
                // An image: a run of no characters at its place.
                out.push((
                    c,
                    Run {
                        start: Location { part, char },
                        chars: 0,
                        drawn: 0,
                        top: span.0,
                        bottom: span.1,
                    },
                ));
            }
            let source = page.sources[g].get(next[g]).copied().flatten();
            if source.is_some() || page.points[g].is_some() {
                after_source = true;
            } else if page.drawn_for[g] == DrawnFor::Start {
                after_source = false;
            }
            if source.is_none() && after_source && page.drawn_for[g] == DrawnFor::Before {
                more.push(c);
            }
            next[g] += 1;
            source
        });
        line.push(source);
    }
    flush(&mut out, &line, first, span, part);
    for c in more {
        let before = out.partition_point(|(at, _)| *at <= c);
        let (at, run) = &mut out[before - 1];
        run.drawn = c + 1 - *at;
    }
    out
}

/// Whether the text of `para`, or of a cell of the table it is, starts at
/// `drawn`.
fn starts_text(para: &Para, drawn: usize) -> bool {
    let Role::Table(spec) = &para.role else {
        return drawn == 0;
    };
    let starts = |row: &Vec<Range<usize>>| row.first().is_some_and(|c| c.start <= drawn);
    let row = spec.rows[..spec.rows.partition_point(starts)].last();
    row.is_some_and(|row| row.iter().any(|c| c.start == drawn))
}

fn flush(
    out: &mut Vec<(usize, Run)>,
    line: &[Option<usize>],
    first: usize,
    span: (f32, f32),
    part: usize,
) {
    for (at, run) in runs(line, part, span.0, span.1) {
        out.push((first + at, run));
    }
}

impl Book {
    pub(crate) fn style(&self) -> &Style {
        &self.style
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// The glyphs of `page` in reading order.
    pub fn glyphs(&self, page: usize) -> Vec<Glyph> {
        self.pages[page].glyphs(&self.style)
    }

    /// Part 0 is the markdown file.
    pub fn locations(&self) -> LocationMap {
        self.map.clone()
    }
}

/// The front matter's language by its first two letters; English when it
/// has none or hypher has no patterns for it.
fn language(lang: Option<&str>) -> Lang {
    let bytes = lang.unwrap_or_default().as_bytes();
    match bytes {
        [a, b, ..] if a.is_ascii_alphabetic() && b.is_ascii_alphabetic() => {
            Lang::from_iso([a.to_ascii_lowercase(), b.to_ascii_lowercase()])
                .unwrap_or(Lang::English)
        }
        _ => Lang::English,
    }
}

/// How a paragraph holds on to its neighbours across a page break.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Tie {
    /// Not split: a caption.
    whole: bool,
    /// Keeps the next paragraph on its page: a figure its caption, a
    /// caption its figure or the rest of the caption.
    keep: bool,
    /// A figure's or table's caption lines, before and after it.
    captioned: Option<usize>,
    /// A caption's figure or table.
    owner: Option<usize>,
    /// The first of the captions over a figure or table: the space that
    /// parts them from the text above is before it.
    opens: bool,
}

/// Ties each figure and table to its captions, by [`runs_of_captions`].
/// `fits` says how many lines a run takes with its owner, given the lines
/// the owner has already; `None` when it is too long to be its caption.
/// Such a run, and one with no owner, is set and broken as a paragraph,
/// though its end next to a table is kept with it.
fn ties(
    paras: &[Para],
    mut fits: impl FnMut(usize, Range<usize>, usize) -> Option<usize>,
) -> Vec<Tie> {
    let mut ties = vec![Tie::default(); paras.len()];
    let mut i = 0;
    while i < paras.len() {
        if !is_caption(&paras[i].role) {
            i += 1;
            continue;
        }
        let start = i;
        while i < paras.len() && is_caption(&paras[i].role) {
            i += 1;
        }
        let captioned = start > 0 && ties[start - 1].captioned.is_some();
        for (run, owner) in runs_of_captions(paras, start..i, captioned) {
            let used = ties[owner].captioned.unwrap_or(0);
            let after = owner < run.start;
            let Some(lines) = fits(owner, run.clone(), used) else {
                if matches!(paras[owner].role, Role::Table(_)) {
                    ties[if after { owner } else { run.end - 1 }].keep = true;
                }
                continue;
            };
            for tie in &mut ties[run.clone()] {
                tie.whole = true;
                tie.keep = true;
                tie.owner = Some(owner);
            }
            if after {
                ties[owner].keep = true;
                ties[run.end - 1].keep = false;
            } else {
                ties[run.start].opens = true;
            }
            ties[owner].captioned = Some(used + lines);
        }
    }
    ties
}

/// A heading, or the image of one that holds nothing else.
fn is_heading(role: &Role) -> bool {
    matches!(
        role,
        Role::Heading(_)
            | Role::Figure {
                heading: Some(_),
                ..
            }
    )
}

fn is_caption(role: &Role) -> bool {
    matches!(role, Role::Caption { .. })
}

/// Which figure or table the captions in `run` belong to, as one run or
/// two: those that open their `<table>` or `<figure>` to that; others to
/// what they directly follow, or, when that is no figure or table, to what
/// they directly precede, if it does not start a page. Between two tables
/// they belong to the second when the first is `captioned` over it.
fn runs_of_captions(
    paras: &[Para],
    run: Range<usize>,
    captioned: bool,
) -> Vec<(Range<usize>, usize)> {
    let owns = |i: usize| matches!(paras[i].role, Role::Figure { .. } | Role::Table(_));
    let table = |i: usize| matches!(paras[i].role, Role::Table(_));
    let before = run.start.checked_sub(1).filter(|&i| owns(i));
    // A figure that starts a page leaves what is before it behind.
    let next = Some(run.end).filter(|&i| i < paras.len() && owns(i) && !paras[i].new_page);
    let own = run
        .clone()
        .find(|&i| paras[i].role == Role::Caption { next: true })
        .filter(|_| next.is_some())
        .unwrap_or(run.end);
    match (before, next) {
        (Some(b), Some(n)) if captioned && table(b) && table(n) => vec![(run, n)],
        (Some(b), next) => [(run.start..own, Some(b)), (own..run.end, next)]
            .into_iter()
            .filter(|(run, _)| !run.is_empty())
            .filter_map(|(run, owner)| Some((run, owner?)))
            .collect(),
        (None, Some(n)) => vec![(run, n)],
        (None, None) => Vec::new(),
    }
}

/// The room the captions over and under table `i` take on the pages of its
/// first and last rows, with the space between them and it, and the
/// headings that keep the table or its captions, those that leave it
/// room to open; 0 where there is none. Of a caption too long to
/// be the table's, that is the two lines that stay with it.
fn captions_room(
    style: &Style,
    paras: &[Para],
    set: &[Vec<SetLine>],
    ties: &[Tie],
    i: usize,
    table: &OnPage,
) -> (f32, f32) {
    let turned = table.turned;
    let own = |c: &usize| ties[*c].owner == Some(i);
    let height = |c: usize| set[c].len() as f32 * style.leading;
    let some = |c: usize, n: usize| set[c].len().min(n) as f32 * style.leading;
    // Upright text is never on the page of a sideways table.
    let long = |c: usize| !turned && is_caption(&paras[c].role) && ties[c].owner.is_none();
    let mut over: f32 = (0..i).rev().take_while(own).map(height).sum();
    let long_over = i > 0 && long(i - 1) && ties[i - 1].keep;
    if over == 0.0 && long_over {
        over = some(i - 1, GIVEN);
    }
    let mut under: f32 = (i + 1..paras.len()).take_while(own).map(height).sum();
    if under == 0.0 && ties[i].keep && i + 1 < paras.len() && long(i + 1) {
        under = some(i + 1, OPENING);
    }
    let (before, after) = (style.leading / 2.0, most_after(style.leading));
    let gap = |h: f32, space: f32| if h > 0.0 { h + space } else { 0.0 };
    if !turned && !long_over {
        let opening = table.table.opening(style, gap(under, after));
        let most = table.frame(style) - over - before - opening;
        over += headings_before(style, paras, set, ties, i, most);
    }
    (gap(over, before), gap(under, after))
}

#[cfg(test)]
thread_local! {
    /// What [`headings_before`] gave: the figure or table, the first of its
    /// captions or itself, and the room.
    static HEADINGS: std::cell::RefCell<Vec<(usize, usize, f32)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The room that the headings which keep figure or table `i` and its caption
/// with them take, with the space over the captions under them; see
/// [`room_over`].
fn headings_before(
    style: &Style,
    paras: &[Para],
    set: &[Vec<SetLine>],
    ties: &[Tie],
    i: usize,
    most: f32,
) -> f32 {
    let of = |j: usize| flow(style, &paras[j], &set[j], ties[j], None);
    let captions = (0..i).rev();
    let captions = captions.take_while(|&j| is_caption(&paras[j].role) && ties[j].keep);
    let first = captions.last().unwrap_or(i);
    if paras[first].new_page {
        return 0.0;
    }
    // Under headings, the space over the captions is not dropped.
    let under = if first < i { of(first).before } else { 0.0 };
    let headings = (0..first).rev();
    let headings = headings.take_while(|&j| is_heading(&paras[j].role));
    let room = room_over(headings.map(of), under, most);
    #[cfg(test)]
    HEADINGS.with_borrow_mut(|all| all.push((i, first, room)));
    room
}

/// Puts half a leading before and after each quote. Where what is on either
/// side of its edge has space of its own, the largest of them counts. None
/// between the paragraphs of one caption: the room kept for it beside its
/// figure or table is that of its lines.
fn space_quotes(style: &Style, paras: &[Para], ties: &[Tie], flows: &mut [Flow]) {
    let half = style.leading / 2.0;
    // The space after the last that has lines, and whether an edge is after
    // it: that of one without lines is the next one's.
    let mut after: Option<f32> = None;
    let mut edge = false;
    let mut owner = None;
    for ((para, tie), flow) in paras.iter().zip(ties).zip(flows) {
        edge |= para.quote_edge && (tie.owner.is_none() || tie.owner != owner);
        owner = tie.owner;
        if flow.lines.is_empty() {
            continue;
        }
        if let (true, Some(after)) = (edge, after) {
            flow.before = (flow.before.max(half) - after).max(0.0);
        }
        edge = false;
        after = Some(if flow.grid_after { half } else { flow.after });
    }
}

/// How a paragraph's lines flow: body and code lines are one leading
/// each; a heading's are its own, with room around it. `tie` keeps a
/// figure and its caption together.
fn flow(style: &Style, para: &Para, lines: &[SetLine], tie: Tie, table: Option<&OnPage>) -> Flow {
    match para.role {
        Role::Table(_) => {
            let t = table.expect("a table is laid out before it flows");
            let units = if t.table.lines.is_empty() {
                Vec::new() // no cells: nothing to draw
            } else {
                t.table.units.iter().map(|u| u.height).collect()
            };
            Flow {
                before: style.leading / 2.0,
                head: t.table.head.then(|| t.table.units[0].height),
                // The top rule or header and two rows: never one row
                // alone at a page's foot.
                min_start: 3,
                grid_after: true,
                turned: t.turned,
                ..Flow::plain(units, true, tie.keep, para.new_page)
            }
        }
        Role::Body { .. } | Role::Code | Role::Caption { .. } => Flow {
            lines: vec![style.leading; lines.len()],
            before: match para.gap {
                true => style.leading,
                false if tie.opens => style.leading / 2.0,
                false => 0.0,
            },
            after: 0.0,
            split: !tie.whole,
            keep: tie.keep,
            new_page: para.new_page,
            ..Flow::plain(Vec::new(), false, false, false)
        },
        Role::Figure {
            height, heading, ..
        } => Flow {
            lines: vec![height],
            before: if para.gap {
                style.leading
            } else {
                style.leading / 2.0
            },
            after: style.leading / 2.0,
            split: false,
            keep: heading.is_some() || tie.keep,
            new_page: para.new_page,
            ..Flow::plain(Vec::new(), false, false, false)
        },
        Role::Heading(level) => {
            let lines: Vec<f32> = lines.iter().map(|l| l.height).collect();
            // One that has no page it fits is broken as a paragraph is.
            let tall = lines.iter().sum::<f32>() > frame(style, false);
            Flow {
                before: match level {
                    1 => 0.0,
                    2 => style.leading,
                    _ => style.leading / 2.0,
                },
                after: style.leading / 2.0,
                tall,
                ..Flow::plain(lines, tall, true, para.new_page)
            }
        }
        // A page's number is painted into the margin, never paginated.
        Role::Folio => unreachable!("a folio is not part of a part"),
        Role::Cell { .. } => unreachable!("a cell is set inside its table"),
    }
}

/// The sources of a glyph whose characters have none: one `None` per
/// page character (its text after NFC, as `PageText` counts it).
fn unsourced(glyph: &SetGlyph) -> Vec<Option<usize>> {
    vec![None; glyph.text.nfc().count()]
}

/// The page characters a glyph gives (its text after NFC, as
/// `PageText` counts it), each with its source character.
fn glyph_chars(text: &Text, glyph: &SetGlyph) -> Vec<Option<usize>> {
    let shown = glyph.text.nfc().count();
    let Some(range) = glyph.drawn().filter(|r| !r.is_empty()) else {
        return vec![None; shown];
    };
    let drawn = &text.string[range.clone()];
    if glyph.text == *drawn && shown == drawn.chars().count() {
        return one_by_one(text, range);
    }
    // Text that is not what was drawn (an image's alt text, a footnote's
    // number, a composed accent): a stretch from the source start, no
    // longer than the source it stands for.
    let start = text.source_of(range.start);
    let len = source_len(text, &range, start);
    (0..shown).map(|i| (i < len).then_some(start + i)).collect()
}

/// The source character of each character of the drawn `range`.
fn one_by_one(text: &Text, range: Range<usize>) -> Vec<Option<usize>> {
    let segments = &text.segments;
    let mut i = segments.partition_point(|s| s.drawn <= range.start) - 1;
    let mut k = text.string[segments[i].drawn..range.start].chars().count();
    let mut exact = one_to_one(text, i);
    let mut out = Vec::new();
    for (b, _) in text.string[range.clone()].char_indices() {
        let at = range.start + b;
        while at >= segment_end(text, i) {
            i += 1;
            k = 0;
            exact = one_to_one(text, i);
        }
        let segment = &segments[i];
        out.push((exact || k < segment.source.len()).then_some(segment.source.start + k));
        k += 1;
    }
    out
}

/// How many source characters the drawn `range` covers, from `start`.
fn source_len(text: &Text, range: &Range<usize>, start: usize) -> usize {
    let segments = &text.segments;
    let last = segments.partition_point(|s| s.drawn < range.end) - 1;
    let segment = &segments[last];
    let end = if one_to_one(text, last) {
        segment.source.start + text.string[segment.drawn..range.end].chars().count()
    } else {
        segment.source.end
    };
    end.saturating_sub(start)
}

fn segment_end(text: &Text, i: usize) -> usize {
    text.segments
        .get(i + 1)
        .map_or(text.string.len(), |next| next.drawn)
}

fn one_to_one(text: &Text, i: usize) -> bool {
    let segment = &text.segments[i];
    text.string[segment.drawn..segment_end(text, i)]
        .chars()
        .count()
        == segment.source.len()
}

#[cfg(test)]
impl SetBook {
    fn glyphs(&self, page: usize) -> Vec<Glyph> {
        self.pages[page].glyphs(&self.style)
    }

    fn all_glyphs(&self) -> Vec<Vec<Glyph>> {
        (0..self.pages.len())
            .map(|page| self.glyphs(page))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chance::{Lcg, seeds};
    use crate::fonts::FaceId;
    use crate::glyphs::MADE;
    use crate::house::{FOLIO_BOTTOM, LEADING, LEFT, LINES, MEASURE, PAPER, TOP, TURNED_WIDTH};
    use crate::paragraphs::no_images;
    use noido_text::{copy_text, on_page};

    // The functions, in Pocketbook's style.
    fn set_parts(parts: &[Content], lang: Lang, images: &mut Images) -> SetBook {
        super::set_parts(&Style::pocketbook(), parts, lang, images)
    }
    fn page_runs(page: &Page, part: usize) -> Vec<(usize, Run)> {
        super::page_runs(&Style::pocketbook(), page, part)
    }

    #[test]
    fn a_glyph_without_source_has_one_none_per_page_character() {
        // "ä" composed: two bytes, one character; "e" and a combining
        // acute: three bytes, two characters, one after NFC.
        let glyph = SetGlyph {
            face: FaceId(0),
            thick: false,
            id: 0,
            size: 10.0,
            x: 0.0,
            advance: 10.0,
            rise: 0.0,
            text: "\u{e4}e\u{301}".into(),
            drawn: None,
            image: None,
        };
        assert_eq!(unsourced(&glyph), vec![None, None]);
    }

    /// The smallest page there can be, for text of `size`.
    fn smallest(size: f64) -> Typography {
        let mm = |points: f64| points / noido_core::POINTS_PER_MM;
        let leading = 1.25 * size;
        let column = mm(6.0 * leading);
        let height = f64::max(70.0, column + 10.0);
        let t = Typography {
            width: 70.0,
            left: 15.0,
            right: 15.0,
            height,
            top: (height - column) / 2.0,
            bottom: (height - column) / 2.0,
            size,
            leading,
            ..Typography::a4()
        };
        assert_eq!(t.clone().fitted(), t);
        assert_eq!(Style::from(&t).lines, 6);
        t
    }

    fn sample() -> String {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/sample.md");
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn twice_the_size_on_twice_the_paper_breaks_alike() {
        // Not Pocketbook itself, which keeps its old way with words too long
        // for a line.
        let one = Typography {
            bottom: Typography::pocketbook().bottom - 0.1,
            ..Typography::pocketbook()
        };
        let two = Typography {
            width: 2.0 * one.width,
            height: 2.0 * one.height,
            top: 2.0 * one.top,
            bottom: 2.0 * one.bottom,
            left: 2.0 * one.left,
            right: 2.0 * one.right,
            size: 2.0 * one.size,
            leading: 2.0 * one.leading,
            ..one.clone()
        };
        // Words too long for a line, among others, each at another place.
        let mut source = sample();
        for n in 0..40 {
            let (before, word) = ("so ".repeat(n), "extraordinarily".repeat(6 + n % 5));
            source += &format!("\n\n{before}{word} and so on, for a line or two more of text");
        }
        let set = |t: &Typography| typeset_with(&source, t);
        let (one, two) = (set(&one), set(&two));
        assert_eq!(one.page_count(), two.page_count());
        for page in 0..one.page_count() {
            let (a, b) = (one.glyphs(page), two.glyphs(page));
            assert_eq!(a.len(), b.len(), "page {page}");
            for (a, b) in a.iter().zip(&b) {
                assert_eq!((&a.text, a.run), (&b.text, b.run), "page {page}");
                for (one, two) in [
                    (a.origin.x, b.origin.x),
                    (a.origin.y, b.origin.y),
                    (a.size, b.size),
                ] {
                    assert!((2.0 * one - two).abs() < 0.05, "page {page}: {a:?}, {b:?}");
                }
            }
        }
    }

    #[test]
    fn text_stays_within_the_margins() {
        let prose = "# A heading that is long enough to break\n\n\
            Text that goes on for a while, with \u{201c}quotes\u{201d}, *emphasis* and \
            extraordinarily incomprehensible words, over several lines[^1].\n\n\
            ## Another\n\n- one\n  - two, which is nested\n    1. three\n\n\
            > A quote that is there as well.\n\n[^1]: The note.\n"
            .repeat(4);
        let large = Typography {
            size: 36.0,
            leading: 45.0,
            ..Typography::a4()
        };
        for t in [
            Typography::pocketbook(),
            Typography::a4(),
            large,
            smallest(6.0),
            smallest(36.0),
        ] {
            let style = Style::from(&t);
            let book = typeset_with(&prose, &t);
            // What hangs, and a rounding.
            let hang = 0.6 * style.body;
            let (left, right) = (style.left - hang, style.left + style.measure + hang);
            let (top, bottom) = (style.top - 0.01, style.top + style.column() + 0.01);
            assert!(book.page_count() > 1);
            for page in 0..book.page_count() {
                for g in book.glyphs(page) {
                    let (x, y) = (g.origin.x, g.origin.y);
                    let end = g.quad.corners[1].x;
                    assert!(x >= left && (end <= right || g.text == " "), "{t:?}: {g:?}");
                    assert!(y >= top && y <= bottom, "{t:?}: {g:?}");
                }
            }
        }
    }

    #[test]
    fn the_smallest_page_takes_anything() {
        let dir = tempfile::TempDir::new().unwrap();
        image::GrayImage::new(100, 5000)
            .save(dir.path().join("tall.png"))
            .unwrap();
        let row = |cell: &dyn Fn(usize) -> String| {
            let cells: Vec<String> = (0..12).map(cell).collect();
            format!("| {} |\n", cells.join(" | "))
        };
        let table = format!(
            "{}{}{}",
            row(&|c| format!("head{c}")),
            row(&|_| "---".into()),
            row(&|c| format!("some words {c}")).repeat(3)
        );
        let source = format!(
            "# One\n\n# Two\n\n# Three that goes on\n\n{}\n\n![](tall.png)\n\n{table}\n\
             Table: its caption, over a few words.\n\n    code = that.is(wider + than) + the.page;\n\nEnd.\n",
            "abcdefgh".repeat(50)
        );
        for size in [6.0, 12.0, 36.0] {
            let t = smallest(size);
            let style = Style::from(&t);
            let images = Images::in_folder(dir.path().to_path_buf());
            let book = typeset_styled(&source, images, &style);
            let mut shown = String::new();
            for page in 0..book.page_count() {
                let glyphs = on_page(book.glyphs(page), style.paper.width, style.paper.height);
                shown.extend(glyphs.iter().map(|g| g.text.as_str()));
            }
            let count = |s: &str, c: char| s.chars().filter(|&x| x == c).count();
            for c in ('a'..='z').chain('0'..='9') {
                let skipped = count("tall.png", c);
                let most = count(&source, c);
                let caption = count("Table", c);
                assert!(
                    count(&shown, c) + skipped + caption >= most,
                    "{size} pt: {c:?} {} of {most}",
                    count(&shown, c)
                );
            }
        }
    }

    #[test]
    fn an_empty_list_item_hangs_its_marker_on_a_line_of_its_own() {
        for (empty, drawn, full) in [
            ("- \n- b\n", "\u{2022}\u{2022}b", "- a\n- b\n"),
            ("1.\n2. b\n", "1.2.b", "1. a\n2. b\n"),
        ] {
            let glyphs = typeset(empty).glyphs(0);
            // Both markers and the text: no stray character between.
            let text: String = glyphs.iter().map(|g| g.text.as_str()).collect();
            assert_eq!(text, drawn, "{empty:?}");
            // The empty item takes a line, as one with text does.
            let y = |glyphs: &[Glyph]| glyphs.iter().find(|g| g.text == "b").unwrap().origin.y;
            let first = glyphs[0].origin.y;
            let full = typeset(full).glyphs(0);
            assert!((y(&glyphs) - first - (y(&full) - full[0].origin.y)).abs() < 1e-3);
        }
    }

    #[test]
    fn one_size_for_all_tables_in_a_book() {
        // Five wrapping columns need 9 pt to fit; the small table follows.
        let cell = "alpha beta gamma delta epsilon zeta eta theta";
        let wide = format!(
            "| A | B | C | D | E |\n|---|---|---|---|---|\n| {cell} | {cell} | {cell} | {cell} | {cell} |\n"
        );
        let md = format!("{wide}\nText.\n\n| Q | Z |\n|---|---|\n| Q | Z |\n");
        let book = typeset(&md);
        let sizes: Vec<f32> = (0..book.page_count())
            .flat_map(|p| book.glyphs(p))
            .filter(|g| g.text == "Q" || g.text == "E")
            .map(|g| g.size)
            .collect();
        assert!(sizes.len() >= 3, "{sizes:?}");
        assert!(sizes.iter().all(|&s| (s - 9.0).abs() < 1e-3), "{sizes:?}");
    }

    #[test]
    fn a_table_without_a_header_leaves_no_row_alone_at_a_page_foot() {
        for fill in 20..34 {
            let mut html = String::from(
                "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>t</title></head><body>",
            );
            html.push_str(&"<p>Filler.</p>".repeat(fill));
            html.push_str("<table>");
            html.push_str(&"<tr><td>Zed</td><td>one</td></tr>".repeat(10));
            html.push_str("</table></body></html>");
            let x = noido_blocks::xhtml::parse(html.as_bytes()).unwrap();
            let set = set_parts(
                &[Content::Blocks(&x.tree, None)],
                Lang::English,
                &mut Images::none(),
            );
            let rows: Vec<usize> = set
                .all_glyphs()
                .iter()
                .map(|page| page.iter().filter(|g| g.text == "Z").count())
                .collect();
            assert!(
                !rows.contains(&1),
                "{fill} paragraphs: rows by page {rows:?}"
            );
        }
    }

    #[test]
    fn the_top_rule_of_a_table_is_with_its_first_row() {
        // The row is taller than a page, in text made smaller to fit.
        for columns in 2..=5 {
            for words in [500, 1500] {
                let cells = "<td>incomprehensibly</td>".repeat(columns);
                let set = set_html(&format!(
                    "<p>Before.</p><table><tr><td>{}</td>{cells}</tr>\
                     <tr><td>Next</td></tr></table>",
                    "word ".repeat(words)
                ));
                for (page, glyphs) in set.pages.iter().enumerate() {
                    let case = format!("{columns} columns, {words} words, page {page}");
                    assert!(glyphs.len() > 0, "{case}: nothing but the rule");
                }
            }
        }
    }

    #[test]
    fn no_text_leaves_a_single_line_on_either_side_of_a_break() {
        let long = "The quick brown fox jumps over the lazy dog and runs on. ".repeat(6);
        let short = "Two lines, or a little more than one, of the same words again.";
        let hebrew = "שלום עולם ספר ".repeat(25);
        let code = "a line of code\n".repeat(7);
        let item = |inner: &str| format!("<li><p>{long}</p>{inner}</li><li><p>{short}</p></li>");
        let kinds = [
            (
                "paragraphs",
                format!("<p>{long}</p><p>{short}</p><p>{long}</p>"),
            ),
            (
                "headings",
                format!("<h2>Part</h2><h3>Section</h3><p>{long}</p><h3>Next</h3><p>{short}</p>"),
            ),
            (
                "a list",
                format!("<ul>{}</ul>", item(&format!("<ol>{}</ol>", item("")))),
            ),
            (
                "a quote",
                format!("<blockquote><p>{long}</p><p>{short}</p></blockquote>"),
            ),
            ("code", format!("<pre>{code}</pre>")),
            (
                "a quote's code",
                format!("<blockquote><pre>{code}</pre></blockquote>"),
            ),
            (
                "right to left",
                format!("<p dir=\"rtl\">{hebrew}</p><p>{long}</p>"),
            ),
            (
                "a note",
                format!(
                    "<p>Text.<a epub:type=\"noteref\" href=\"#n\">1</a></p>\
                     <aside epub:type=\"footnote\" id=\"n\"><p>{long}</p><p>{short}</p></aside>"
                ),
            ),
        ];
        for (kind, body) in kinds {
            let mut broken = 0;
            for fill in LINES - 18..=LINES {
                let html = format!(
                    "<html xmlns=\"http://www.w3.org/1999/xhtml\" \
                     xmlns:epub=\"http://www.idpf.org/2007/ops\"><head><title>t</title></head>\
                     <body>{}{body}</body></html>",
                    filler(fill)
                );
                let x = noido_blocks::xhtml::parse(html.as_bytes()).unwrap();
                let parts = [Content::Blocks(&x.tree, None)];
                let set = set_parts(&parts, Lang::English, &mut Images::none());
                let part = &set.parts[0];
                let last_page = part.placed.last().unwrap().page;
                for flow in fill..part.paras.len() {
                    let pages: Vec<usize> = (part.placed.iter())
                        .filter(|at| at.flow == flow)
                        .map(|at| at.page)
                        .collect();
                    let (Some(&first), Some(&last)) = (pages.first(), pages.last()) else {
                        continue;
                    };
                    let on = |page| pages.iter().filter(|p| **p == page).count();
                    let case = format!("{kind} after {fill}: paragraph {}", flow - fill);
                    if first != last {
                        broken += 1;
                        assert!(on(first) > 1 && on(last) > 1, "{case}: {pages:?}");
                    }
                    if is_heading(&part.paras[flow].role) {
                        let under = part.placed.iter().filter(|at| at.flow > flow);
                        let under = under.filter(|at| at.page == last).count();
                        assert!(under > 1, "{case}: nothing under it");
                    }
                }
                assert!(last_page <= 2, "{kind} after {fill}");
            }
            assert!(broken > 0, "{kind}: never broken over a page");
        }
    }

    fn set_html(body: &str) -> SetBook {
        set_with(body, &mut Images::none())
    }

    fn set_with(body: &str, images: &mut Images) -> SetBook {
        let html = format!(
            "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>t</title></head>\
             <body>{body}</body></html>"
        );
        let x = noido_blocks::xhtml::parse(html.as_bytes()).unwrap();
        set_parts(&[Content::Blocks(&x.tree, None)], Lang::English, images)
    }

    /// The images of `set`: the page, top and height of each.
    fn images_in(set: &SetBook) -> Vec<(usize, f32, f32)> {
        let part = &set.parts[0];
        let figures = part.placed.iter().filter_map(|at| {
            let Role::Figure { height, .. } = part.paras[at.flow].role else {
                return None;
            };
            Some((at.page, at.y, height))
        });
        figures.collect()
    }

    /// The pages a word is on, a repeated header's included.
    fn pages_with(set: &SetBook, word: &str) -> Vec<usize> {
        (0..set.pages.len())
            .filter(|&p| {
                let text: String = set.glyphs(p).iter().map(|g| g.text.as_str()).collect();
                text.contains(word)
            })
            .collect()
    }

    /// No glyph is below the text block, on either side of the paper.
    fn assert_on_the_page(set: &SetBook, case: &str) {
        for (p, page) in set.all_glyphs().iter().enumerate() {
            for g in page {
                assert!(
                    g.origin.y <= TOP + LINES as f32 * LEADING + 0.01
                        && g.origin.x <= LEFT + MEASURE + 5.0,
                    "{case}, page {p}: {:?} at {:?}",
                    g.text,
                    g.origin
                );
            }
        }
    }

    fn filler(n: usize) -> String {
        "<p>Filler.</p>".repeat(n)
    }

    /// `n` rows, the first saying "First" and the last "Last", with
    /// `words` words more in one cell; `head` over them.
    fn rows_of(n: usize, words: usize, head: bool) -> String {
        let mut out = String::new();
        if head {
            out.push_str("<tr><th>Head</th><th>Other</th></tr>");
        }
        for i in 0..n {
            let first = if i == 0 { "First" } else { "" };
            let last = if i + 1 == n { "Last" } else { "" };
            // Its mark opens and closes the row: a split row has "Last" at
            // its end.
            out.push_str(&format!(
                "<tr><td>{first} row</td><td>{}{last} end</td></tr>",
                "word ".repeat(words)
            ));
        }
        out
    }

    /// Rows, and words in each: short, long, with rows of a third, a half
    /// and nearly all of a page, and one row longer than a page.
    const SHAPES: [(usize, usize); 9] = [
        (1, 0),
        (3, 0),
        (29, 0),
        (60, 0),
        (4, 60),
        (3, 80),
        (3, 110),
        (2, 152),
        (1, 300),
    ];

    #[test]
    fn a_caption_over_a_table_is_with_its_first_row() {
        for (n, words) in SHAPES {
            for head in [true, false] {
                let rows = rows_of(n, words, head);
                for fill in 0..32 {
                    let case = format!("{n} rows of {words}, head {head}, after {fill}");
                    let set = set_html(&format!(
                        "{}<table><caption>Caption</caption>{rows}</table>",
                        filler(fill)
                    ));
                    let caption = pages_with(&set, "Caption");
                    assert_eq!(caption, pages_with(&set, "First"), "{case}");
                    assert_on_the_page(&set, &case);
                }
            }
        }
    }

    #[test]
    fn a_caption_under_a_table_is_with_its_last_row() {
        for (n, words) in SHAPES {
            for head in [true, false] {
                let rows = rows_of(n, words, head);
                for fill in 0..32 {
                    let case = format!("{n} rows of {words}, head {head}, after {fill}");
                    let set = set_html(&format!(
                        "{}<table>{rows}</table><p class=\"caption\">Caption</p>",
                        filler(fill)
                    ));
                    let caption = pages_with(&set, "Caption");
                    assert_eq!(caption, pages_with(&set, "Last"), "{case}");
                    assert_on_the_page(&set, &case);
                }
            }
        }
    }

    #[test]
    fn a_caption_under_a_table_leaves_no_page_for_it_nearly_empty() {
        // The table goes on from the page it starts on, whether or not its
        // caption fits under it.
        for (fill, n) in (6..10).flat_map(|fill| (5..29).map(move |n| (fill, n))) {
            let set = set_html(&format!(
                "{}<table>{}</table><p class=\"caption\">Caption</p>",
                filler(fill),
                rows_of(n, 0, true)
            ));
            assert_eq!(pages_with(&set, "First"), [0], "{n} rows after {fill}");
        }
    }

    #[test]
    fn a_sideways_table_keeps_its_captions() {
        let cells = |mark: &str, words: usize| {
            let mut row = format!("<td>{mark}{}</td>", "word ".repeat(words));
            row.push_str(&"<td>incomprehensibilities</td>".repeat(4));
            format!("<tr>{row}</tr>")
        };
        let short = (2..32).map(|n| (n, 0));
        let tall = (2..5).flat_map(|n| (4..60).step_by(4).map(move |words| (n, words)));
        for (n, words) in short.chain(tall) {
            let mut rows = cells("First ", words);
            for _ in 2..n {
                rows.push_str(&cells("", words));
            }
            // The mark in its last cell: a split row ends with that.
            rows.push_str(&cells("", words).replacen("</td></tr>", " Last</td></tr>", 1));
            let set = set_html(&format!(
                "<p>Text.</p><table><caption>Over</caption>{rows}</table>\
                 <p class=\"caption\">Under</p><p>After.</p>"
            ));
            assert!(set.parts[0].turned.contains(&true), "sideways");
            let case = format!("{n} rows of {words}");
            assert_eq!(
                pages_with(&set, "Over"),
                pages_with(&set, "First"),
                "{case}"
            );
            assert_eq!(
                pages_with(&set, "Under"),
                pages_with(&set, "Last"),
                "{case}"
            );
            assert_on_the_page(&set, &case);
        }
    }

    #[test]
    fn a_heading_a_caption_and_its_table_start_together() {
        for fill in 0..32 {
            let set = set_html(&format!(
                "{}<h2>Section</h2><table><caption>Caption</caption>{}</table>",
                filler(fill),
                rows_of(4, 60, true)
            ));
            let caption = pages_with(&set, "Caption");
            assert_eq!(pages_with(&set, "Section"), caption, "after {fill}");
            assert_eq!(pages_with(&set, "First"), caption, "after {fill}");
        }
    }

    #[test]
    fn what_is_over_a_short_table_moves_on_with_it_for_a_caption_under_it() {
        // Too short to be parted, the table goes on whole when there is
        // no room for the caption under it: so must what keeps it.
        let mut parted = Vec::new();
        for (n, head) in (1..=4).flat_map(|n| [(n, true), (n, false)]) {
            for (heading, caption) in [(true, false), (false, true), (true, true)] {
                for fill in 0..32 {
                    let set = set_html(&format!(
                        "{}{}<table>{}{}</table><p class=\"caption\">Under</p>",
                        filler(fill),
                        if heading { "<h2>Section</h2>" } else { "" },
                        if caption {
                            "<caption>Over</caption>"
                        } else {
                            ""
                        },
                        rows_of(n, 0, head)
                    ));
                    let case = format!(
                        "{n} rows, head {head}, heading {heading}, caption {caption}, after {fill}"
                    );
                    assert_on_the_page(&set, &case);
                    let first = pages_with(&set, "First");
                    if (heading && pages_with(&set, "Section") != first)
                        || (caption && pages_with(&set, "Over") != first)
                        || pages_with(&set, "Under") != pages_with(&set, "Last")
                    {
                        parted.push(case);
                    }
                }
            }
        }
        assert!(parted.is_empty(), "{parted:#?}");
    }

    #[test]
    fn a_captioned_figure_leaves_room_for_an_image_in_the_heading_over_it() {
        for heading in [20, 100, 200] {
            let set = set_with(
                &format!(
                    "<h1><img src=\"{heading}.png\"/></h1><figure><img src=\"300.png\"/>\
                     <figcaption>Caption {}</figcaption></figure>",
                    "word ".repeat(30)
                ),
                &mut Images::of_heights(&[heading, 300]),
            );
            let pages: Vec<usize> = images_in(&set).iter().map(|i| i.0).collect();
            assert_eq!(pages, [0, 0], "a heading of {heading}");
            assert_eq!(pages_with(&set, "Caption"), [0], "a heading of {heading}");
            assert_on_the_page(&set, &format!("a heading of {heading}"));
        }
    }

    #[test]
    fn a_figure_under_many_headings_keeps_a_sensible_size() {
        for headings in 0..36 {
            for (height, smallest) in [(50, 50.0), (400, 108.5)] {
                for caption in [0, 100] {
                    let mut html = "<h3>Part</h3>".repeat(headings);
                    html.push_str(&format!(
                        "<h3>Last</h3><figure><img src=\"{height}.png\"/>\
                         <figcaption>Caption {}</figcaption></figure><p>After.</p>",
                        "word ".repeat(caption)
                    ));
                    let set = set_with(&html, &mut Images::of_heights(&[height]));
                    let case = format!("{height} pt under {headings}, {caption} words");
                    let (page, top, drawn) = images_in(&set)[0];
                    assert!(drawn >= smallest - 0.5, "{case}: {drawn} pt");
                    assert_eq!(pages_with(&set, "Caption"), [page], "{case}");
                    assert_eq!(pages_with(&set, "Last"), [page], "{case}");
                    // Nothing is set over it.
                    let part = &set.parts[0];
                    let over = part.placed.iter().any(|at| {
                        at.page == page
                            && !matches!(part.paras[at.flow].role, Role::Figure { .. })
                            && at.y + 1.0 > top
                            && at.y + 1.0 < top + drawn
                    });
                    assert!(!over, "{case}: text over it");
                    assert_on_the_page(&set, &case);
                }
            }
        }
    }

    /// `n` words, each its own: "w0 w1 …".
    fn words(n: usize) -> String {
        let all: Vec<_> = (0..n).map(|i| format!("w{i}")).collect();
        all.join(" ")
    }

    /// Per page, how many lines of paragraph `flow` it has.
    fn lines_by_page(set: &SetBook, flow: usize) -> Vec<(usize, usize)> {
        let mut out: Vec<(usize, usize)> = Vec::new();
        for at in set.parts[0].placed.iter().filter(|at| at.flow == flow) {
            match out.last_mut() {
                Some((page, n)) if *page == at.page => *n += 1,
                _ => out.push((at.page, 1)),
            }
        }
        out
    }

    #[test]
    fn a_heading_taller_than_a_page_is_all_on_the_paper() {
        for level in 1..=6 {
            for n in [100, 400, 3000] {
                let case = format!("h{level}, {n} words");
                let text = words(n);
                let set = set_html(&format!(
                    "<p>Before it.</p><h{level}>{text}</h{level}><p>{}</p>",
                    "End ".repeat(100)
                ));
                assert_on_the_page(&set, &case);
                // Each word once, in order, with its place in the source.
                let mut read = Vec::new();
                for (page, glyphs) in set.all_glyphs().iter().enumerate() {
                    let text = PageText::new(glyphs.clone());
                    let copied = copy_text(&[(&text, 0..text.char_count())]);
                    read.extend(copied.split_whitespace().map(str::to_string));
                    let at = set.map.location(page, 0).unwrap();
                    assert_eq!(set.map.line(at).unwrap().0, page, "{case}");
                    // Nothing else is there, so this is the page's number.
                    let number = PAPER.height - FOLIO_BOTTOM;
                    let free = set.ink[page].free_between(number - 2.0, number - 1.0);
                    assert!(!free, "{case}: no number on page {page}");
                }
                let read: Vec<_> = read.iter().filter(|w| w.starts_with('w')).collect();
                let expected: Vec<_> = text.split(' ').collect();
                assert_eq!(read, expected, "{case}");
                // No line of it alone, and two of what follows with its end.
                let heading = lines_by_page(&set, 1);
                assert!(heading.iter().all(|&(_, n)| n >= 2), "{case}: {heading:?}");
                let after = lines_by_page(&set, 2)[0];
                assert_eq!(after.0, heading.last().unwrap().0, "{case}");
                assert!(after.1 >= 2, "{case}");
            }
        }
    }

    #[test]
    fn a_heading_as_tall_as_a_page_stays_whole() {
        let set = |lines: usize| {
            let lines = vec!["Line"; lines].join("<br/>");
            set_html(&format!("<p>Before.</p><h3>{lines}</h3><p>After.</p>"))
        };
        assert_eq!(lines_by_page(&set(LINES), 1), [(1, LINES)]);
        // The space over it leaves one line less on the page it starts on.
        assert_eq!(lines_by_page(&set(LINES + 1), 1), [(0, LINES - 2), (1, 3)]);
    }

    #[test]
    fn what_a_long_heading_keeps_leaves_room_for_its_last_lines() {
        // A figure that would fill the page with its caption, and a table
        // whose first row would.
        let row = format!("<tr><td>First {}</td></tr>", "word ".repeat(400));
        let table = format!("<table><caption>Cap</caption>{row}</table>");
        let figure = "<figure><img src=\"400.png\"/><figcaption>Cap</figcaption></figure>";
        for (kept, name) in [(figure, "figure"), (table.as_str(), "table")] {
            for n in (140..260).step_by(3) {
                let case = format!("{name}, {n} words");
                let html = format!("<h1>{}</h1>{kept}<p>After.</p>", words(n));
                let set = set_with(&html, &mut Images::of_heights(&[400]));
                assert_on_the_page(&set, &case);
                let heading = lines_by_page(&set, 0);
                assert!(heading.len() > 1, "{case}: {heading:?}");
                assert!(heading.iter().all(|&(_, n)| n >= 2), "{case}: {heading:?}");
                let last = heading.last().unwrap().0;
                assert_eq!(pages_with(&set, "Cap"), [last], "{case}");
                if name == "figure" {
                    assert_eq!(images_in(&set)[0].0, last, "{case}");
                } else {
                    assert_eq!(pages_with(&set, "First"), [last], "{case}");
                }
            }
        }
    }

    #[test]
    fn a_heading_over_a_long_one_takes_no_room_from_the_figure_under_it() {
        // It is on a page before the figure's, with the long one's start.
        let figure = "<figure><img src=\"400.png\"/><figcaption>Cap</figcaption></figure>";
        let height = |over: &str| {
            let html = format!("{over}<h2>{}</h2>{figure}<p>After.</p>", words(400));
            images_in(&set_with(&html, &mut Images::of_heights(&[400])))[0].2
        };
        assert_eq!(height("<h3>Short</h3>"), height(""));
    }

    #[test]
    fn a_long_heading_is_one_entry_in_the_outline() {
        let text = words(400);
        let book = typeset(&format!("Before.\n\n## {text}\n\nAfter.\n\n## Next\n"));
        let outline = book.outline();
        let titles: Vec<_> = outline.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, [text.as_str(), "Next"]);
        let target = |n: usize| match outline[n].target {
            Some(noido_engine::LinkTarget::Internal(at)) => at.page,
            ref other => panic!("{other:?}"),
        };
        assert_eq!((target(0), target(1)), (0, 1));
        assert_eq!(book.page_count(), 2);
    }

    #[test]
    fn a_figure_with_no_room_under_a_headings_image_goes_on_with_its_caption() {
        let set = set_with(
            "<h1><img src=\"400.png\"/></h1><figure><img src=\"300.png\"/>\
             <figcaption>Caption</figcaption></figure>",
            &mut Images::of_heights(&[400, 300]),
        );
        let images = images_in(&set);
        assert_eq!((images[1].0, images[1].2), (1, 300.0));
        assert_eq!(pages_with(&set, "Caption"), [1]);
    }

    #[test]
    fn a_caption_over_a_figures_image_goes_with_it_not_the_image_before() {
        let caption = "<figcaption>Caption</figcaption>";
        let img = "<img src=\"300.png\"/>";
        let heading = "<h1><img src=\"400.png\"/></h1>";
        let before = "<figure><img src=\"400.png\"/><figcaption>First</figcaption></figure>";
        // The page of the second image, and of the caption.
        let pages = |body: &str| {
            let set = set_with(body, &mut Images::of_heights(&[300, 400]));
            assert_on_the_page(&set, body);
            let images = images_in(&set);
            (images[1].0, pages_with(&set, "Caption"))
        };
        for over in [heading, before] {
            for figure in [
                format!("{caption}{img}"),
                format!("{img}{caption}"),
                format!("{caption}{img}{img}"),
            ] {
                let body = format!("{over}<figure>{figure}</figure>");
                assert_eq!(pages(&body), (1, vec![1]), "{body}");
            }
            // With several over it, the caption is the last one's.
            let several = format!("{over}<figure>{img}{img}{caption}</figure>");
            assert_eq!(pages(&several), (1, vec![2]), "{several}");
        }
        // Without an image of its own it is the one's before it.
        let none = format!("{heading}<figure>{caption}<p>Text.</p></figure>{img}");
        assert_eq!(pages(&none), (1, vec![0]));
        // First, the figure before it still has its own.
        let set = set_with(
            &format!("{before}<figure>{caption}{img}</figure>"),
            &mut Images::of_heights(&[300, 400]),
        );
        assert_eq!(pages_with(&set, "First"), [0]);
    }

    #[test]
    fn what_belongs_together_is_together_and_set_once() {
        let headings = [
            "<h2>Part</h2><h3>Section</h3>",
            "<h2><img src=\"60.png\"/></h2><h3>Section</h3>",
            "<h1><img src=\"200.png\"/></h1>",
        ];
        let table = |rows| format!("<table><caption>Over</caption>{rows}</table>");
        let owners = [
            "<p><img src=\"250.png\"/></p>".to_string(),
            table(rows_of(3, 0, false)),
            table(rows_of(3, 110, true)),
            table(rows_of(1, 170, true)),
        ];
        for (heading, owner) in headings
            .iter()
            .flat_map(|h| owners.iter().map(move |o| (h, o)))
        {
            for fill in [0, 9, 26] {
                let set = set_with(
                    &format!(
                        "{}{heading}{owner}<p class=\"caption\">Under</p>",
                        filler(fill)
                    ),
                    &mut Images::of_heights(&[60, 200, 250]),
                );
                let case = format!("{heading}{owner:.40} after {fill}");
                assert_on_the_page(&set, &case);
                assert!(set.pages.iter().all(|page| page.len() > 0), "{case}");
                let part = &set.parts[0];
                let lines: Vec<(usize, usize)> =
                    part.placed.iter().map(|at| (at.flow, at.line)).collect();
                let each = (0..part.set.len())
                    .flat_map(|flow| (0..part.set[flow].len()).map(move |line| (flow, line)));
                assert_eq!(lines, each.collect::<Vec<_>>(), "{case}: every line once");
                // From the first heading to the start of what it is over.
                let page =
                    |flow: usize| part.placed.iter().find(|at| at.flow == flow).unwrap().page;
                let of = |what: fn(&Role) -> bool| part.paras.iter().position(|p| what(&p.role));
                let first = page(of(is_heading).unwrap());
                let owner =
                    of(|r| matches!(r, Role::Table(_) | Role::Figure { heading: None, .. }));
                let owner = owner.unwrap();
                assert!((fill..=owner).all(|i| page(i) == first), "{case}");
                // And the end of that with the caption under it.
                let end = part
                    .placed
                    .iter()
                    .rfind(|at| at.flow == owner)
                    .unwrap()
                    .page;
                assert_eq!(page(owner + 1), end, "{case}");
            }
        }
    }

    #[test]
    fn a_tall_first_row_leaves_room_for_the_headings_over_its_caption() {
        let mut parted = Vec::new();
        for headings in ["<h2>Section</h2>", "<h2>Section</h2><h3>Part</h3>"] {
            for head in [true, false] {
                for words in (130..200).step_by(5) {
                    for fill in [0, 3, 15] {
                        let set = set_html(&format!(
                            "{}{headings}<table><caption>Caption</caption>{}</table>",
                            filler(fill),
                            rows_of(3, words, head)
                        ));
                        let case = format!("{headings}, head {head}, {words} words, after {fill}");
                        assert_on_the_page(&set, &case);
                        let first = pages_with(&set, "First");
                        if pages_with(&set, "Section") != first
                            || pages_with(&set, "Caption") != first
                        {
                            parted.push(case);
                        }
                    }
                }
            }
        }
        assert!(parted.is_empty(), "{parted:#?}");
    }

    #[test]
    fn a_table_under_a_heading_has_its_first_row_there() {
        // Without a caption: neither the top rule nor the header alone.
        let mut parted = Vec::new();
        for headings in ["<h2>Section</h2>", "<h2>Part</h2><h3>Section</h3>"] {
            for (head, words) in [true, false]
                .into_iter()
                .flat_map(|h| (100..200).step_by(5).map(move |w| (h, w)))
            {
                for fill in [0, 3, 15] {
                    let set = set_html(&format!(
                        "{}{headings}<table>{}</table>",
                        filler(fill),
                        rows_of(3, words, head)
                    ));
                    let case = format!("{headings}, head {head}, {words} words, after {fill}");
                    assert_on_the_page(&set, &case);
                    if pages_with(&set, "Section") != pages_with(&set, "First") {
                        parted.push(case);
                    }
                }
            }
        }
        assert!(parted.is_empty(), "{parted:#?}");
    }

    #[test]
    fn a_heading_makes_room_only_for_what_opens_the_table() {
        // Under 200 pt of image: a row over two pages needs a few lines
        // there, not the caption after its end; a short one only itself.
        for (heading, rows, over, under) in [
            (200, rows_of(1, 170, true), 0, 90),
            (200, rows_of(1, 900, false), 0, 90),
            (200, rows_of(3, 110, true), 0, 90),
            (200, rows_of(3, 0, true), 90, 90),
            (340, rows_of(2, 0, false), 0, 0),
        ] {
            let caption = |n: usize| match n {
                0 => String::new(),
                n => format!("Caption {}", "word ".repeat(n)),
            };
            let set = set_with(
                &format!(
                    "<h1><img src=\"{heading}.png\"/></h1>\
                     <table><caption>{}</caption>{rows}</table>\
                     <p class=\"caption\">Under {}</p>",
                    caption(over),
                    caption(under)
                ),
                &mut Images::of_heights(&[heading]),
            );
            let case = format!("{heading} pt, {over} words over, {under} under");
            assert_eq!(pages_with(&set, "First"), [0], "{case}");
            assert_eq!(
                pages_with(&set, "Under"),
                pages_with(&set, "Last"),
                "{case}"
            );
            assert_on_the_page(&set, &case);
        }
    }

    #[test]
    fn a_table_with_no_room_under_a_heading_leaves_nothing_there() {
        // The image leaves less than a split row's three lines, but room
        // for the top rule, or the header.
        for head in [true, false] {
            for heading in [375, 385, 400] {
                let set = set_with(
                    &format!(
                        "<h1><img src=\"{heading}.png\"/></h1><table>{}</table>",
                        rows_of(3, 60, head)
                    ),
                    &mut Images::of_heights(&[heading]),
                );
                let case = format!("under {heading}, head {head}");
                assert_eq!(pages_with(&set, "First"), [1], "{case}");
                assert_eq!(set.ink[0].rule_count(), 0, "{case}");
            }
        }
    }

    #[test]
    fn a_tall_row_leaves_room_for_the_lines_of_a_too_long_caption() {
        let long = "word ".repeat(400);
        let mut parted = Vec::new();
        for head in [true, false] {
            for words in (150..200).step_by(5) {
                for fill in [0, 3, 15] {
                    let case = format!("head {head}, {words} words, after {fill}");
                    let rows = rows_of(3, words, head);
                    let set = set_html(&format!(
                        "{}<table><caption>Caption {long}tail</caption>{rows}</table>",
                        filler(fill)
                    ));
                    assert_on_the_page(&set, &case);
                    if pages_with(&set, "tail") != pages_with(&set, "First") {
                        parted.push(format!("over: {case}"));
                    }
                    let set = set_html(&format!(
                        "{}<table>{rows}</table><p class=\"caption\">Caption {long}</p>",
                        filler(fill)
                    ));
                    assert_on_the_page(&set, &case);
                    if pages_with(&set, "Caption") != pages_with(&set, "Last") {
                        parted.push(format!("under: {case}"));
                    }
                }
            }
        }
        assert!(parted.is_empty(), "{parted:#?}");
    }

    #[test]
    fn a_too_long_captions_last_two_lines_are_with_the_first_row() {
        let mut parted = Vec::new();
        for head in [true, false] {
            for words in (100..200).step_by(15) {
                for long in [250, 400] {
                    let set = set_html(&format!(
                        "<table><caption>Caption {}</caption>{}</table>",
                        "word ".repeat(long),
                        rows_of(3, words, head)
                    ));
                    let case = format!("head {head}, {words} words under {long}");
                    assert_on_the_page(&set, &case);
                    let caption = set.parts[0].placed.iter().filter(|at| at.flow == 0);
                    let pages: Vec<usize> = caption.map(|at| at.page).collect();
                    let first = pages_with(&set, "First")[0];
                    if pages[pages.len() - 2..] != [first; 2] {
                        parted.push(case);
                    }
                }
            }
        }
        assert!(parted.is_empty(), "{parted:#?}");
    }

    #[test]
    fn a_table_gives_one_of_two_tall_rows_to_the_caption_under_it() {
        // Where the last two rows have no room with the caption, one goes.
        let mut sparse = Vec::new();
        for words in (60..130).step_by(5) {
            for under in [1, 30, 60] {
                let tall = "word ".repeat(words);
                let set = set_html(&format!(
                    "<table><tr><th>Head</th><th>Other</th></tr>\
                     <tr><td>First</td><td>row</td></tr>\
                     <tr><td>Second</td><td>{tall}</td></tr>\
                     <tr><td>Third</td><td>{tall}Last</td></tr></table>\
                     <p class=\"caption\">Under {}</p>",
                    "word ".repeat(under)
                ));
                let case = format!("{words} words, {under} under");
                assert_on_the_page(&set, &case);
                assert_eq!(
                    pages_with(&set, "Under"),
                    pages_with(&set, "Last"),
                    "{case}"
                );
                if set.pages.len() > 2 {
                    sparse.push(case);
                }
            }
        }
        assert!(sparse.is_empty(), "{sparse:#?}");
    }

    #[test]
    fn a_table_of_one_tall_row_keeps_the_captions_on_both_sides() {
        let mut parted = Vec::new();
        for (over, under) in [(0, 0), (60, 60), (10, 100), (100, 10)] {
            for head in [true, false] {
                for words in (60..340).step_by(8) {
                    let set = set_html(&format!(
                        "<p>Text.</p><table><caption>Over {}</caption>{}</table>\
                         <p class=\"caption\">Under {}</p>",
                        "word ".repeat(over),
                        rows_of(1, words, head),
                        "word ".repeat(under)
                    ));
                    let case = format!("{over} over, {under} under, head {head}, {words} words");
                    assert_on_the_page(&set, &case);
                    if pages_with(&set, "Over") != pages_with(&set, "First")
                        || pages_with(&set, "Under") != pages_with(&set, "Last")
                    {
                        parted.push(case);
                    }
                }
            }
        }
        assert!(parted.is_empty(), "{parted:#?}");
    }

    #[test]
    fn the_end_of_a_table_is_not_looked_for_past_it() {
        let tables = 200;
        LOOKED_AT.set(0);
        let set = set_html(&"<table><tr><td>a</td></tr></table><p>b</p>".repeat(tables));
        assert!(set.pages.len() > 1);
        // Each has two units, its top rule and its row, then the text.
        let looked = LOOKED_AT.get();
        assert!(looked <= 3 * tables, "{looked} looked at");
    }

    /// Which table each caption goes with: the paragraph that owns it.
    fn owners(body: &str) -> Vec<Option<usize>> {
        let set = set_html(body);
        // By where they are: a caption is set to its table's width, so by
        // the page it moves to with it.
        ["One", "Two"]
            .iter()
            .map(|word| {
                let page = pages_with(&set, word)[0];
                ["Aaa", "Bbb"]
                    .iter()
                    .position(|t| pages_with(&set, t).contains(&page))
            })
            .collect()
    }

    #[test]
    fn a_caption_between_two_tables_is_with_its_own() {
        // The first table fills its page but for one line, so that a
        // caption is on the page of the table it belongs to.
        let table = |word: &str, n: usize| {
            format!(
                "<tr><td>{word}</td></tr>{}",
                "<tr><td>x</td></tr>".repeat(n)
            )
        };
        let (a, b) = (table("Aaa", 19), table("Bbb", 5));
        // Each table's own <caption>, and the second's alone.
        assert_eq!(
            owners(&format!(
                "<table><caption>One</caption>{a}</table><table><caption>Two</caption>{b}</table>"
            )),
            [Some(0), Some(1)]
        );
        assert_eq!(
            owners(&format!(
                "<p>One</p><table>{a}</table><table><caption>Two</caption>{b}</table>"
            )),
            [Some(0), Some(1)]
        );
        // Caption paragraphs above each.
        assert_eq!(
            owners(&format!(
                "<p class=\"caption\">One</p><table>{a}</table>\
                 <p class=\"caption\">Two</p><table>{b}</table>"
            )),
            [Some(0), Some(1)]
        );
    }

    #[test]
    fn caption_paragraphs_under_each_table_stay_under_them() {
        let b = rows_of(5, 0, false);
        let set = set_html(&format!(
            "{}<table>{b}</table><p class=\"caption\">One</p>\
             <table>{b}</table><p class=\"caption\">Two</p>",
            filler(20)
        ));
        // The second table doesn't fit on the first page; the caption of
        // the first does, and stays.
        assert_eq!(pages_with(&set, "One"), [0]);
        assert_eq!(pages_with(&set, "Two"), [1]);
    }

    #[test]
    fn a_long_caption_over_a_narrow_table_stays_on_the_page() {
        // Up to 15 lines at the full measure: twice that at half of it.
        for words in (20..400).step_by(10) {
            let set = set_html(&format!(
                "<p>Text.</p><table><caption>Caption {}tail</caption>{}</table>",
                "word ".repeat(words),
                rows_of(4, 0, true)
            ));
            let case = format!("{words} words");
            assert_on_the_page(&set, &case);
            // Its end, at least, is with the table.
            assert_eq!(
                pages_with(&set, "tail"),
                pages_with(&set, "First"),
                "{case}"
            );
        }
    }

    #[test]
    fn a_long_caption_in_a_list_is_set_whatever_its_length() {
        // Too long at its narrow table's width, it gets all the room
        // beside the marker; over half a page there too, none does.
        let mut failed = Vec::new();
        for list in list_kinds() {
            for depth in [1, 3] {
                for words in [100, 400] {
                    let html = in_lists(
                        &list,
                        depth,
                        &format!(
                            "<table><caption>{}</caption>{}</table>",
                            "word ".repeat(words),
                            rows_of(3, 0, true)
                        ),
                    );
                    if std::panic::catch_unwind(|| pages_of(&html)).is_err() {
                        failed.push(format!("{list} x{depth}, {words} words"));
                    }
                }
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn a_caption_longer_than_a_page_breaks_and_ends_with_its_table() {
        for words in (500..700).step_by(5) {
            let long = "word ".repeat(words);
            let rows = rows_of(4, 0, true);
            let set = set_html(&format!(
                "<table><caption>Caption {long}tail</caption>{rows}</table>"
            ));
            assert_eq!(
                pages_with(&set, "tail"),
                pages_with(&set, "First"),
                "{words}"
            );
            assert_on_the_page(&set, "over");
            let set = set_html(&format!(
                "{}<table>{rows}</table><p class=\"caption\">Caption {long}</p>",
                filler(words % 31)
            ));
            assert_eq!(
                pages_with(&set, "Caption"),
                pages_with(&set, "Last"),
                "{words}"
            );
            assert_on_the_page(&set, "under");
        }
    }

    #[test]
    fn a_caption_over_a_table_has_room_above_it() {
        // A <caption>, and caption paragraphs before the table, as some
        // books write them.
        for captions in [
            "<table><caption>Rivers</caption>",
            "<p class=\"caption1\">Rivers</p><p class=\"captiona\">Wet</p><table>",
        ] {
            let html = format!(
                "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>t</title></head><body>\
                 <p>Text.</p>{captions}\
                 <tr><th>Qq</th><th>Continent</th></tr>\
                 <tr><td>Nile</td><td>Africa</td></tr>\
                 </table></body></html>"
            );
            let x = noido_blocks::xhtml::parse(html.as_bytes()).unwrap();
            let set = set_parts(
                &[Content::Blocks(&x.tree, None)],
                Lang::English,
                &mut Images::none(),
            );
            let glyphs = &set.glyphs(0);
            let y = |text: &str| glyphs.iter().find(|g| g.text == text).unwrap().origin.y;
            let gap = y("R") - y("T");
            assert!(gap >= 1.5 * LEADING - 0.01, "{captions}: {gap}");
            // And as before between the caption and its table.
            assert!(y("Q") - y("R") >= LEADING, "{captions}");
        }
    }

    #[test]
    fn a_tied_caption_sits_over_its_table() {
        let x = noido_blocks::xhtml::parse(
            b"<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>t</title></head><body>\
              <table><caption>Rivers</caption>\
              <tr><th>River</th><th>Continent</th><th>Length</th></tr>\
              <tr><td>Mississippi</td><td>North America</td><td>6275</td></tr>\
              </table></body></html>",
        )
        .unwrap();
        let set = set_parts(
            &[Content::Blocks(&x.tree, None)],
            Lang::English,
            &mut Images::none(),
        );
        let glyphs = &set.glyphs(0);
        let first = |text: &str| glyphs.iter().find(|g| g.text == text).unwrap();
        let caption = first("R");
        let river = glyphs.iter().filter(|g| g.text == "R").nth(1).unwrap();
        assert!(caption.origin.y < river.origin.y);
        let table_left = glyphs
            .iter()
            .filter(|g| g.origin.y > caption.origin.y + 1.0)
            .map(|g| g.origin.x)
            .fold(f32::MAX, f32::min);
        assert!(
            (caption.origin.x - table_left).abs() < 0.5,
            "{} vs {table_left}",
            caption.origin.x
        );
        // The table is narrower than the measure: centred, not at its left.
        assert!(table_left > LEFT + 10.0, "{table_left}");
    }

    /// `html` in `depth` lists, each opened by `list`, an item's text
    /// before what it holds.
    fn in_lists(list: &str, depth: usize, html: &str) -> String {
        let close = if list.starts_with("<ul") {
            "</li></ul>"
        } else {
            "</li></ol>"
        };
        format!(
            "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>t</title></head><body>\
             {}{html}{}</body></html>",
            format!("{list}<li><p>x</p>").repeat(depth),
            close.repeat(depth)
        )
    }

    /// A list of each kind of marker: a bullet, and the numbers 1 to 20.
    fn list_kinds() -> Vec<String> {
        std::iter::once("<ul>".to_string())
            .chain((1..=20).map(|n| format!("<ol start=\"{n}\">")))
            .collect()
    }

    /// Sets `html`; the pages' glyphs.
    fn pages_of(html: &str) -> Vec<Vec<Glyph>> {
        let x = noido_blocks::xhtml::parse(html.as_bytes()).unwrap();
        let parts = [Content::Blocks(&x.tree, None)];
        set_parts(&parts, Lang::English, &mut Images::none()).all_glyphs()
    }

    #[test]
    fn a_captioned_table_as_wide_as_its_list_is_set() {
        // As wide as the room beside the marker: the room and its left,
        // both rounded, need not add up to the measure again.
        let mut failed = Vec::new();
        for list in list_kinds() {
            for depth in 1..=6 {
                for columns in 2..=4 {
                    let row = "<td>alpha beta gamma delta epsilon zeta eta theta</td>";
                    let html = in_lists(
                        &list,
                        depth,
                        &format!(
                            "<table><caption>C</caption><tr>{}</tr></table>",
                            row.repeat(columns)
                        ),
                    );
                    let set = std::panic::catch_unwind(|| pages_of(&html));
                    let fits = set.is_ok_and(|pages| {
                        let glyphs = pages.iter().flatten();
                        let mut captions = glyphs.filter(|g| g.text == "C");
                        captions.any(|g| (LEFT..LEFT + MEASURE).contains(&g.origin.x))
                    });
                    if !fits {
                        failed.push(format!("{list} x{depth}, {columns} columns"));
                    }
                }
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    /// The markers "•" and "N." on the pages, joined where they touch:
    /// text, page, left and baseline, on a turned page in its frame.
    fn markers_in(set: &SetBook) -> Vec<(String, usize, f32, f32)> {
        let mut out: Vec<(String, usize, f32, f32)> = Vec::new();
        let part = &set.parts[0];
        for at in &part.placed {
            let line = &part.set[at.flow][at.line];
            let mut end = f32::NEG_INFINITY;
            let hung = |g: &&SetGlyph| g.drawn.is_none() && g.text != "\u{ad}";
            for g in line.glyphs.iter().filter(hung) {
                match out.last_mut() {
                    Some(last) if (g.x - end).abs() < 0.01 => last.0.push_str(&g.text),
                    _ => out.push((
                        g.text.to_string(),
                        at.page,
                        g.x,
                        at.y + line.ascent - g.rise,
                    )),
                }
                end = g.x + g.advance;
            }
        }
        out
    }

    /// Where `text`'s first glyph is, in the frame of its page: page, left
    /// and baseline.
    fn place_of(set: &SetBook, text: &str) -> (usize, f32, f32) {
        let part = &set.parts[0];
        let found = part.placed.iter().find_map(|at| {
            let line = &part.set[at.flow][at.line];
            let drawn: Vec<_> = line.glyphs.iter().filter(|g| g.drawn.is_some()).collect();
            let string: String = drawn.iter().map(|g| g.text.as_str()).collect();
            let y = at.y + line.ascent;
            string.starts_with(text).then(|| (at.page, drawn[0].x, y))
        });
        found.unwrap_or_else(|| panic!("no {text:?}"))
    }

    const TWO_ROWS: &str = "<tr><td>Alpha</td><td>one</td></tr><tr><td>Beta</td><td>two</td></tr>";
    const HEADED: &str = "<tr><th>Alpha</th><th>one</th></tr><tr><td>Beta</td><td>two</td></tr>";

    #[test]
    fn an_item_that_opens_with_a_table_has_its_marker_beside_the_first_line() {
        let cases = [
            (format!("<table>{TWO_ROWS}</table>"), "Alpha"),
            (format!("<table>{HEADED}</table>"), "Alpha"),
            (
                format!("<table><caption>Cap</caption>{TWO_ROWS}</table>"),
                "Cap",
            ),
            (
                format!("<table>{TWO_ROWS}<caption>Cap</caption></table>"),
                "Alpha",
            ),
            (
                format!("<p class=\"caption\">Cap</p><table>{HEADED}</table>"),
                "Cap",
            ),
            // The first cell, or the whole first row, says nothing.
            (
                "<table><tr><td/><td>Alpha</td></tr></table>".to_string(),
                "Alpha",
            ),
        ];
        for (item, first) in cases {
            let plain = format!("<ol start=\"9\"><li>Plain</li><li>{item}</li></ol>");
            let set = set_html(&plain);
            let markers = markers_in(&set);
            let texts: Vec<_> = markers.iter().map(|m| m.0.as_str()).collect();
            assert_eq!(texts, ["9.", "10."], "{item}");
            let (page, left, y) = place_of(&set, first);
            assert_eq!(markers[1].1, page, "{item}");
            assert!((markers[1].3 - y).abs() < 1e-3, "{item}: {markers:?}, {y}");
            // The widest number is flush with the margin, as before text.
            assert!(markers[1].2.abs() < 1e-3, "{item}: {markers:?}");
            assert!(left > markers[1].2 + 11.0, "{item}: {left}");
        }
    }

    #[test]
    fn a_blank_first_row_has_the_marker_beside_it() {
        let set = set_html("<ul><li><table><tr><td/></tr><tr><td>Beta</td></tr></table></li></ul>");
        let markers = markers_in(&set);
        assert_eq!(markers.len(), 1, "{markers:?}");
        // A row over Beta's.
        let (_, _, y) = place_of(&set, "Beta");
        assert!((y - markers[0].3 - 19.0).abs() < 1e-3, "{markers:?}, {y}");
    }

    #[test]
    fn both_markers_of_nested_items_that_open_with_a_table_are_beside_it() {
        for caption in ["", "<caption>Alpha over</caption>"] {
            let set = set_html(&format!(
                "<ol><li><ul><li><table>{caption}{TWO_ROWS}</table></li></ul></li></ol>"
            ));
            let paragraph = set_html("<ol><li><ul><li>Alpha</li></ul></li></ol>");
            let (markers, plain) = (markers_in(&set), markers_in(&paragraph));
            assert_eq!(markers.len(), 2, "{caption}: {markers:?}");
            let (_, _, y) = place_of(&set, "Alpha");
            for (marker, plain) in markers.iter().zip(&plain) {
                assert_eq!((&marker.0, marker.1), (&plain.0, 0), "{caption}");
                assert!((marker.2 - plain.2).abs() < 1e-3, "{caption}: {markers:?}");
                assert!((marker.3 - y).abs() < 1e-3, "{caption}: {markers:?}");
            }
        }
    }

    #[test]
    fn a_table_over_several_pages_has_its_marker_once() {
        for (words, rows) in [(0, 60), (300, 2)] {
            for head in [true, false] {
                let rows = rows_of(rows, words, head);
                let set = set_html(&format!(
                    "{}<ul><li><table>{rows}</table></li></ul>",
                    filler(3)
                ));
                assert!(set.pages.len() > 1);
                let markers = markers_in(&set);
                let first = place_of(&set, if head { "Head" } else { "First" });
                let found: Vec<_> = markers.iter().map(|m| (m.0.as_str(), m.1)).collect();
                assert_eq!(found, [("\u{2022}", first.0)], "{words} words, {head}");
                assert!((markers[0].3 - first.2).abs() < 1e-3);
                // In the glyphs as well, the repeated headers among them.
                let drawn = set.all_glyphs().into_iter().flatten();
                assert_eq!(drawn.filter(|g| g.text == "\u{2022}").count(), 1);
            }
        }
    }

    #[test]
    fn a_sideways_table_has_its_marker_in_the_lists_margin() {
        let row = "<td>internationalization</td>".repeat(5);
        for caption in ["", "<caption>Cap</caption>"] {
            let set = set_html(&format!(
                "<ol><li><table>{caption}<tr>{row}</tr></table></li></ol>"
            ));
            assert!(set.parts[0].turned.contains(&true), "sideways");
            let markers = markers_in(&set);
            assert_eq!(markers.len(), 1, "{markers:?}");
            let first = if caption.is_empty() { "inter" } else { "Cap" };
            let (page, _, y) = place_of(&set, first);
            assert_eq!((markers[0].0.as_str(), markers[0].1), ("1.", page));
            assert!((markers[0].3 - y).abs() < 1e-3, "{markers:?}, {y}");
            assert!(markers[0].2.abs() < 1e-3, "{markers:?}");
            // Nothing is set over it, nor past the frame.
            let part = &set.parts[0];
            let inset = part.paras.last().unwrap().inset;
            let cells = part.set.iter().flatten().flat_map(|l| &l.glyphs);
            for g in cells.filter(|g| g.drawn.is_some()) {
                assert!(g.x >= inset - 1.0, "{caption}: {:?} at {}", g.text, g.x);
                assert!(g.x + g.advance <= TURNED_WIDTH + 1.0, "{}", g.x);
            }
        }
        // One that no marker is beside has the whole page.
        let set = set_html(&format!(
            "<ol><li><p>Text.</p><table><tr>{row}</tr></table></li></ol>"
        ));
        assert!(set.parts[0].turned.contains(&true), "sideways");
        let outside = set_html(&format!("<table><tr>{row}</tr></table>"));
        let left = place_of(&outside, "inter").1;
        assert!((place_of(&set, "inter").1 - left).abs() < 1e-3);
    }

    /// Asserts that `html`, a list whose item opens with a table, is set
    /// sideways at 8 to 9 points with `expected` markers beside `first`,
    /// and in the middle of the room beside them.
    fn assert_turned_beside(html: &str, first: &str, expected: &[&str]) -> SetBook {
        let set = set_html(html);
        let part = &set.parts[0];
        assert!(part.turned.contains(&true), "sideways: {html}");
        let markers = markers_in(&set);
        let found: Vec<_> = markers.iter().map(|m| m.0.as_str()).collect();
        assert_eq!(found, expected, "{html}");
        let (page, _, y) = place_of(&set, first);
        for (_, on, _, at) in &markers {
            assert_eq!(*on, page, "{markers:?}");
            assert!((at - y).abs() < 1e-3, "{markers:?}, {y}");
        }
        // The outermost has the margin the list has on an upright page.
        assert!(markers[0].2.abs() < 1e-3, "{markers:?}");
        let table = part.set.last().unwrap();
        let cells = || (table.iter().flat_map(|l| &l.glyphs)).filter(|g| g.drawn.is_some());
        assert!(cells().all(|g| (8.0..=9.0).contains(&g.size)), "{html}");
        // It fits: no word is broken.
        assert!(
            !table
                .iter()
                .flat_map(|l| &l.glyphs)
                .any(|g| g.text == "\u{ad}")
        );
        let left = cells().map(|g| g.x).fold(f32::MAX, f32::min);
        let right = cells().map(|g| g.x + g.advance).fold(f32::MIN, f32::max);
        let inset = part.paras.last().unwrap().inset;
        let (before, after) = (left - inset, TURNED_WIDTH - right);
        assert!(before > 2.0 && after > 2.0, "no room: {before}, {after}");
        assert!((before - after).abs() < 1.0, "{before} is not {after}");
        set
    }

    /// Rows of one long word to a cell: at 8 to 9 points they fit
    /// sideways, with some points left.
    fn wide_rows(columns: usize) -> String {
        let row = |word: &str| format!("<tr>{}</tr>", format!("<td>{word}</td>").repeat(columns));
        row("Counterrevolution") + &row("incomprehensible")
    }

    #[test]
    fn a_sideways_table_with_room_is_centred_beside_its_marker() {
        let rows = wide_rows(5);
        for (list, end, marker) in [("<ol>", "</ol>", "1."), ("<ul>", "</ul>", "\u{2022}")] {
            for (caption, first) in [("", "Counter"), ("<caption>Cap</caption>", "Cap")] {
                let html = format!("{list}<li><table>{caption}{rows}</table></li>{end}");
                assert_turned_beside(&html, first, &[marker]);
            }
        }
    }

    #[test]
    fn a_sideways_table_in_a_nested_list_has_both_markers() {
        let html = format!(
            "<ol><li><ul><li><table>{}</table></li></ul></li></ol>",
            wide_rows(5)
        );
        let set = assert_turned_beside(&html, "Counter", &["1.", "\u{2022}"]);
        let markers = markers_in(&set);
        assert!(markers[1].2 > markers[0].2, "{markers:?}");
    }

    #[test]
    fn a_turned_page_reads_its_marker_first_then_the_cells() {
        let row = |a, b| format!("<tr>{a}{b}</tr>").replace('W', "Constitutionally");
        let html = format!(
            "<ol><li><table>{}{}</table></li></ol>",
            row(
                "<td>aW</td><td>bW</td>",
                "<td>cW</td><td>dW</td><td>eW</td>"
            ),
            row("<td>f</td><td>g</td>", "<td>h</td><td>i</td><td>j</td>"),
        );
        let set = assert_turned_beside(&html, "aConst", &["1."]);
        let (page, ..) = place_of(&set, "aConst");
        let drawn: String = set.glyphs(page).iter().map(|g| g.text.as_str()).collect();
        let cells = ["a", "b", "c", "d", "e"].map(|c| format!("{c}Constitutionally"));
        assert_eq!(drawn, format!("1.{}fghij", cells.concat()));
        // And as it is copied.
        let text = PageText::new(set.glyphs(page));
        let copied = copy_text(&[(&text, 0..text.char_count())]);
        let words: Vec<_> = copied.split_whitespace().collect();
        let mut expected = vec!["1."];
        expected.extend(cells.iter().map(String::as_str));
        expected.extend(["f", "g", "h", "i", "j"]);
        assert_eq!(words, expected);
    }

    #[test]
    fn a_caption_of_the_table_before_its_list_is_clear_of_its_marker() {
        let row = "<td>alpha beta gamma delta epsilon zeta eta theta</td>".repeat(3);
        let set = set_html(&format!(
            "<table><tr>{row}</tr></table>\
             <ul><li><p class=\"caption\">Cap {}</p></li></ul>",
            "word ".repeat(30)
        ));
        let markers = markers_in(&set);
        assert_eq!(markers.len(), 1, "{markers:?}");
        let (_, left, y) = place_of(&set, "Cap");
        assert!((markers[0].3 - y).abs() < 1e-3);
        let inset = set.parts[0].paras[1].inset;
        assert!(left >= inset - 1e-3, "{left} in {inset}");
    }

    #[test]
    fn a_table_in_a_quote_and_its_caption_stay_between_the_insets() {
        let row = "<td>alpha beta gamma delta epsilon zeta eta theta</td>".repeat(3);
        let set = set_html(&format!(
            "<blockquote><table><caption>Cap {}</caption><tr>{row}</tr></table></blockquote>",
            "word ".repeat(30)
        ));
        let part = &set.parts[0];
        assert!(!part.turned.contains(&true), "upright");
        let step = 1.5 * crate::house::BODY;
        for g in part.set.iter().flatten().flat_map(|l| &l.glyphs) {
            if g.drawn.is_some() && !g.text.trim().is_empty() {
                assert!(g.x >= step - 1.0, "{:?} at {}", g.text, g.x);
                let end = g.x + g.advance;
                assert!(end <= MEASURE - step + 2.0, "{:?} ends at {end}", g.text);
            }
        }
    }

    /// Each line of a chapter: its page, its top, its height, and its text.
    fn lines_of(set: &SetBook) -> Vec<(usize, f32, f32, String)> {
        let part = &set.parts[0];
        (part.placed.iter())
            .map(|at| {
                let line = &part.set[at.flow][at.line];
                let text = line.glyphs.iter().map(|g| g.text.as_str()).collect();
                let height = match part.paras[at.flow].role {
                    Role::Figure { height, .. } => height,
                    _ => LEADING,
                };
                (at.page, at.y, height, text)
            })
            .collect()
    }

    /// The space over the line that has `text`, to the line before it.
    fn space_over(set: &SetBook, text: &str) -> f32 {
        let lines = lines_of(set);
        let n = lines.iter().position(|l| l.3.contains(text));
        let n = n.unwrap_or_else(|| panic!("no {text:?} in {lines:?}"));
        assert_eq!(lines[n - 1].0, lines[n].0, "{text:?} opens a page");
        lines[n].1 - lines[n - 1].1 - lines[n - 1].2
    }

    fn assert_space(set: &SetBook, text: &str, leadings: f32) {
        let space = space_over(set, text);
        assert!(
            (space - leadings * LEADING).abs() < 0.01,
            "{space} over {text:?}, not {leadings} leadings"
        );
    }

    #[test]
    fn a_quote_has_half_a_line_over_and_under_it_whatever_is_in_it() {
        for quote in [
            "<p>first</p><p>last</p>",
            "<ul><li>first</li><li>last</li></ul>",
            "<pre>first\nlast</pre>",
            "first",
            "<ul><li><p>first</p><p>last</p></li></ul>",
        ] {
            let set = set_html(&format!(
                "<p>before</p><blockquote>{quote}</blockquote><p>after</p>"
            ));
            assert_space(&set, "first", 0.5);
            assert_space(&set, "after", 0.5);
            if quote.contains("last") {
                assert_space(&set, "last", 0.0);
            }
        }
    }

    #[test]
    fn where_quotes_meet_their_space_is_not_added_up() {
        for (body, spaces) in [
            // One in the middle of another.
            (
                "<p>x</p><blockquote><p>a</p><blockquote><p>b</p></blockquote><p>c</p>\
                 </blockquote><p>d</p>",
                [("a", 0.5), ("b", 0.5), ("c", 0.5), ("d", 0.5)],
            ),
            // At its start and its end; two in a row.
            (
                "<p>x</p><blockquote><blockquote><p>a</p></blockquote><p>b</p></blockquote>\
                 <blockquote><p>c</p><blockquote><p>y</p></blockquote></blockquote><p>d</p>",
                [("a", 0.5), ("b", 0.5), ("c", 0.5), ("d", 0.5)],
            ),
        ] {
            let set = set_html(body);
            for (text, leadings) in spaces {
                assert_space(&set, text, leadings);
            }
        }
    }

    #[test]
    fn the_larger_space_counts_where_a_quote_meets_something_with_its_own() {
        // A heading has half a line under it, and a line or half over it.
        let set = set_html(
            "<p>x</p><h2>one</h2><blockquote><p>a</p></blockquote><h2>two</h2><p>y</p>\
             <blockquote><p>b</p></blockquote><h3>three</h3><p>z</p>",
        );
        let heading = |set: &SetBook, text: &str| {
            let part = &set.parts[0];
            let has = |at: &&crate::pages::Placed| {
                let glyphs = &part.set[at.flow][at.line].glyphs;
                glyphs.iter().map(|g| g.text.as_str()).collect::<String>() == text
            };
            let at = part.placed.iter().find(has).unwrap();
            (at.y, at.y + part.set[at.flow][at.line].height)
        };
        let top = |text: &str| lines_of(&set).iter().find(|l| l.3 == text).unwrap().1;
        assert!((top("a") - heading(&set, "one").1 - LEADING / 2.0).abs() < 0.01);
        let over = heading(&set, "two").0 - top("a") - LEADING;
        assert!((over - LEADING).abs() < 0.01, "{over}");
        let over = heading(&set, "three").0 - top("b") - LEADING;
        assert!((over - LEADING / 2.0).abs() < 0.01, "{over}");
    }

    #[test]
    fn figures_and_tables_at_the_edges_of_a_quote_keep_their_one_space() {
        let image = "<p><img src='50.png'/></p>";
        let set = set_with(
            &format!(
                "<p>x</p><blockquote>{image}</blockquote><p>a</p>\
             <blockquote><p>b</p>{image}</blockquote><p>c</p>"
            ),
            &mut Images::of_heights(&[50]),
        );
        let lines = lines_of(&set);
        for n in [1, 4] {
            // The figure, and what follows it.
            let over = lines[n].1 - lines[n - 1].1 - lines[n - 1].2;
            assert!((over - LEADING / 2.0).abs() < 0.01, "{over}: {lines:?}");
            let under = lines[n + 1].1 - lines[n].1 - lines[n].2;
            assert!((under - LEADING / 2.0).abs() < 0.01, "{under}: {lines:?}");
        }
        let table = "<table><tr><td>t</td></tr></table>";
        let plain = set_html(&format!("<p>x</p>{table}<p>a</p>"));
        let quoted = set_html(&format!("<p>x</p><blockquote>{table}</blockquote><p>a</p>"));
        let tops = |set: &SetBook| lines_of(set).iter().map(|l| l.1).collect::<Vec<_>>();
        assert_eq!(tops(&plain), tops(&quoted));
    }

    #[test]
    fn quotes_in_a_caption_leave_it_with_its_figure_or_table_and_the_heading_before() {
        let caption = "<p>one</p><blockquote><p>two</p></blockquote><p>three</p>";
        let image = "<img src='600.png'/>";
        let page = |set: &SetBook, text: &str| {
            let lines = lines_of(set);
            lines.iter().find(|l| l.3.contains(text)).unwrap().0
        };
        for over in [false, true] {
            let caption = format!("<figcaption>{caption}</figcaption>");
            let figure = match over {
                true => format!("<h2>head</h2><figure>{caption}{image}</figure>"),
                false => format!("<p>x</p><figure>{image}{caption}</figure>"),
            };
            let set = set_with(&figure, &mut Images::of_heights(&[600]));
            let at = images_in(&set)[0].0;
            assert_eq!([page(&set, "one"), page(&set, "three")], [at; 2], "{over}");
            if over {
                assert_eq!(page(&set, "head"), at);
            }
        }
        let quoted = |text: &str| format!("<blockquote><p class='caption'>{text}</p></blockquote>");
        for words in (100..560).step_by(5) {
            let set = set_html(&format!(
                "<p>x</p><table>{}</table><p class='caption'>capa</p>{}\
                 <p class='caption'>capc</p>{}<p class='caption'>cape</p><p>after</p>",
                rows_of(1, words, true),
                quoted("capb"),
                quoted("capd"),
            ));
            let at = page(&set, "capa");
            assert!(pages_with(&set, "Last").contains(&at), "{words}");
            assert_eq!(page(&set, "cape"), at, "{words}");
        }
    }

    #[test]
    fn a_quote_edge_before_a_paragraph_without_lines_is_that_of_the_next() {
        let style = Style::pocketbook();
        let paras = [false, true, false].map(|quote_edge| Para {
            quote_edge,
            ..drawn(Role::Body { indent: false }, "")
        });
        let ties = [Tie::default(); 3];
        let mut flows = [1, 0, 1].map(|n| Flow::plain(vec![style.leading; n], true, false, false));
        space_quotes(&style, &paras, &ties, &mut flows);
        assert_eq!(flows.map(|f| f.before), [0.0, 0.0, style.leading / 2.0]);
    }

    #[test]
    fn a_quote_that_draws_nothing_has_no_space() {
        for quote in ["", "<p></p>", "<ul></ul>", "<table></table>"] {
            let set = set_html(&format!("<p>a</p><blockquote>{quote}</blockquote><p>b</p>"));
            assert_space(&set, "b", 0.0);
        }
    }

    #[test]
    fn a_quote_has_no_space_at_the_edge_of_a_page() {
        for before in 0..LINES {
            for inside in 1..6 {
                let paras = |n: usize, text: &str| format!("<p>{text}</p>").repeat(n);
                let set = set_html(&format!(
                    "{}<blockquote>{}</blockquote>{}",
                    paras(before, "x"),
                    paras(inside, "q"),
                    paras(LINES + 3, "y")
                ));
                let lines = lines_of(&set);
                for two in lines.windows(2) {
                    let (a, b) = (&two[0], &two[1]);
                    let case = format!("{before} {inside}: {a:?} {b:?}");
                    if a.0 != b.0 {
                        assert!((b.1 - TOP).abs() < 0.01, "{case}");
                    } else if a.3 == b.3 {
                        assert!((b.1 - a.1 - LEADING).abs() < 0.01, "{case}");
                    } else {
                        assert!((b.1 - a.1 - 1.5 * LEADING).abs() < 0.01, "{case}");
                    }
                }
                assert!((lines[0].1 - TOP).abs() < 0.01);
            }
        }
    }

    #[test]
    fn a_table_in_a_quote_is_sized_for_the_room_there() {
        for letters in 6..24 {
            let cell = format!("<td>{}</td>", "m".repeat(letters));
            let set = set_html(&format!(
                "<blockquote><table><tr>{}</tr></table></blockquote>",
                cell.repeat(3)
            ));
            let part = &set.parts[0];
            let glyphs = || part.set.iter().flatten().flat_map(|l| &l.glyphs);
            // A line for each cell.
            let broken = part.set.iter().flatten().count() > 3;
            let smallest = glyphs().any(|g| g.size < 8.0);
            if part.turned.contains(&true) || smallest {
                continue;
            }
            assert!(!broken, "a word of {letters} letters is broken");
        }
    }

    const USUAL: &str = "<p>The usual paragraph, the longest.</p>";

    #[test]
    fn a_gap_is_a_blank_line_but_not_at_the_top_of_a_page() {
        let set = set_html(&format!(
            "<div>{USUAL}<p style='margin-top:3em'>gap</p><p>on</p>\
             <p style='margin-top:3em; page-break-before:always'>top</p></div>"
        ));
        let y = |text| place_of(&set, text);
        let usual = y("The usual paragraph, the longest.");
        assert!((y("gap").2 - usual.2 - 2.0 * LEADING).abs() < 1e-3);
        assert!((y("on").2 - y("gap").2 - LEADING).abs() < 1e-3);
        assert_eq!((y("top").0, y("top").2), (usual.0 + 1, usual.2));
    }

    #[test]
    fn a_page_break_starts_a_page_whatever_comes_after_it() {
        let brk = "style='page-break-before:always'";
        for next in [
            format!("<p {brk}>next</p>"),
            format!("<h2 {brk}>next</h2>"),
            format!("<h3>head</h3><p {brk}>next</p>"),
            format!("<ul {brk}><li>next</li></ul>"),
            format!("<table {brk}><tr><td>next</td></tr></table>"),
            format!("<pre {brk}>next</pre>"),
        ] {
            let set = set_html(&format!("<p>a</p>{next}"));
            assert_eq!(set.pages.len(), 2, "{next}");
            // One at the start of a chapter leaves no blank page.
            let set = set_html(&next);
            let pages = if next.contains("h3") { 2 } else { 1 };
            assert_eq!(set.pages.len(), pages, "{next}");
        }
    }

    #[test]
    fn a_marker_beside_a_table_is_read_as_one_beside_text() {
        // The characters of the page, each with its source, up to the end
        // of the first cell.
        let read = |body: &str| {
            let set = set_html(body);
            let page = PageText::new(set.glyphs(0));
            let text = copy_text(&[(&page, 0..page.char_count())]);
            let end = text.find("Alpha").unwrap() + "Alpha".len();
            let at: Vec<_> = (0..text[..end].chars().count())
                .map(|c| set.map.location(0, c))
                .collect();
            (text[..end].to_string(), at, set.map.page_start(0))
        };
        let plain = read("<ol><li>Alpha</li></ol>");
        assert_eq!(
            read(&format!("<ol><li><table>{TWO_ROWS}</table></li></ol>")),
            plain
        );
        assert_eq!(
            read(&format!("<ol><li><table>{HEADED}</table></li></ol>")),
            plain
        );
        let captioned =
            "<ol><li><table><caption>Alpha</caption><tr><td>x</td></tr></table></li></ol>";
        assert_eq!(read(captioned), plain);
    }

    #[test]
    fn runs_leave_out_glyphs_the_window_does_not_show() {
        let style = Style::pocketbook();
        let mut line = Shaper::new().set_at(
            &drawn(Role::Body { indent: false }, "abc"),
            &Notes(HashMap::new()),
            Lang::English,
            200.0,
        );
        // The third is where the second was: no gap makes a space there.
        line[0].glyphs[2].x = line[0].glyphs[1].x;
        line[0].glyphs[1].x = 1000.0;
        let mut glyphs = PageGlyphs::default();
        glyphs.add_line(&style, &line[0], 100.0, false);
        let page = Page {
            glyphs,
            sources: vec![vec![Some(0)], vec![Some(1)], vec![Some(2)]],
            spans: vec![(100.0, 110.0); 3],
            points: vec![None; 3],
            drawn_for: vec![DrawnFor::Nothing; 3],
            ink: PageInk::default(),
        };
        let offsets: Vec<usize> = page_runs(&page, 0).iter().map(|(at, _)| *at).collect();
        assert_eq!(offsets, [0, 1]);
    }

    #[test]
    fn finding_the_runs_of_a_page_makes_each_glyph_once() {
        MADE.set(0);
        let book = typeset("Some words on a page.\n");
        assert_eq!(MADE.get(), book.pages[0].len());
    }

    #[test]
    fn the_places_in_the_source_are_held_for_a_page_at_a_time() {
        HELD.set(0);
        let book = typeset(&"Filler.\n\n".repeat(200));
        assert!(book.page_count() > 5);
        let pages = (0..book.page_count()).map(|p| book.glyphs(p).len());
        assert_eq!(HELD.get(), pages.max().unwrap());
    }

    #[test]
    fn the_pages_of_a_book_are_kept_without_room_to_spare() {
        let book = typeset(&"Some words on a page.\n\n".repeat(200));
        assert!(book.page_count() > 5);
        for (page, ink) in book.pages.iter().zip(&book.ink) {
            assert_eq!((page.spare(), ink.spare()), (0, 0));
        }
    }

    #[test]
    fn the_lines_of_a_book_are_held_without_room_to_spare() {
        let blocks = parse(&"Some words that fill a line, and then some more. ".repeat(20));
        let book = set_parts(
            &[Content::Blocks(&blocks, None)],
            Lang::English,
            &mut Images::none(),
        );
        let lines: Vec<&SetLine> = book.parts[0].set.iter().flatten().collect();
        assert!(lines.len() > 5);
        for line in lines {
            assert_eq!(line.glyphs.capacity(), line.glyphs.len());
        }
    }

    #[test]
    fn each_line_on_a_page_is_its_own_run_counted_from_0() {
        let book = typeset("# Title\n\nOne paragraph.\n\nAnother one.\n");
        let glyphs = book.glyphs(0);
        let mut lines: Vec<(f32, u32)> = Vec::new();
        for g in &glyphs {
            match lines.last() {
                Some(&(y, run)) if y == g.origin.y => assert_eq!(g.run, run),
                _ => lines.push((g.origin.y, g.run)),
            }
        }
        let runs: Vec<u32> = lines.iter().map(|&(_, run)| run).collect();
        assert_eq!(runs, [0, 1, 2]);
    }

    #[test]
    fn each_part_starts_a_page_and_counts_its_own_characters() {
        let (one, two) = (parse("One.\n"), parse("Two.\n"));
        let book = set_parts(
            &[Content::Blocks(&one, None), Content::Blocks(&two, None)],
            Lang::English,
            &mut Images::none(),
        );
        assert_eq!(book.pages.len(), 2);
        let map = &book.map;
        assert_eq!(map.location(0, 0), Some(Location { part: 0, char: 0 }));
        assert_eq!(map.location(1, 0), Some(Location { part: 1, char: 0 }));
        assert!(book.parts[1].placed.iter().all(|at| at.page == 1));
    }

    #[test]
    fn a_part_without_text_still_has_a_place() {
        let one = parse("One.\n");
        let drawn = Para {
            role: Role::Body { indent: false },
            text: Text {
                string: "A title page".to_string(),
                styles: vec![],
                segments: vec![],
            },
            prefix: None,
            markers: Vec::new(),
            inset: 0.0,
            inset_right: 0.0,
            new_page: false,
            quote_edge: false,
            gap: false,
            align: Side::Start,
            hang: 0.0,
            note: None,
            heading: None,
            images: Vec::new(),
        };
        let book = set_parts(
            &[Content::Blocks(&one, None), Content::Drawn(vec![drawn])],
            Lang::English,
            &mut Images::none(),
        );
        assert_eq!(book.pages.len(), 2);
        let map = &book.map;
        assert_eq!(map.page_start(1), Some(Location { part: 1, char: 0 }));
        let chars = PageText::new(book.glyphs(1)).char_count();
        assert!(chars > 0);
        for c in 0..chars {
            let at = map.location(1, c);
            assert!(at.is_none() || at == Some(Location { part: 1, char: 0 }));
        }
    }

    #[test]
    fn an_epub_is_set_in_its_language_and_english_without_one() {
        let language_of = |name: &str| {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures")
                .join(name);
            let epub = noido_epub::open(&std::fs::read(path).unwrap(), 8 << 20).unwrap();
            epub_language(&epub)
        };
        assert_eq!(language_of("book.epub"), Lang::Swedish);
        assert_eq!(language_of("book2.epub"), Lang::English);
    }

    #[test]
    fn markdown_images_without_a_folder_keep_their_stand_in() {
        let book = typeset("![a cat](cat.png)\n");
        let text: String = book.glyphs(0).iter().map(|g| g.text.as_str()).collect();
        assert_eq!(text, "a cat");
        assert!(book.ink.iter().all(|ink| ink.images.is_empty()));
        // Set in italic: another face than the same words as plain text.
        let face_of = |md: &str| {
            let (paras, notes) = paragraphs(&parse(md), &mut no_images, &mut Shaper::new());
            let lines = Shaper::new().set(&paras[0], &notes, Lang::English);
            assert!(lines[0].glyphs.iter().all(|g| g.image.is_none()));
            lines[0].glyphs[0].face
        };
        assert_ne!(face_of("![a cat](cat.png)\n"), face_of("a cat\n"));
    }

    #[test]
    fn an_added_hyphen_copies_away() {
        let (paras, notes) = paragraphs(
            &parse("An internationalization of representation, extraordinarily.\n"),
            &mut no_images,
            &mut Shaper::new(),
        );
        let lines = Shaper::new().set_at(&paras[0], &notes, Lang::English, 120.0);
        let hyphenated = lines
            .iter()
            .any(|l| l.glyphs.iter().any(|g| g.text == "\u{ad}"));
        assert!(hyphenated, "{lines:#?}");
        let style = Style::pocketbook();
        let mut glyphs = PageGlyphs::default();
        for (i, line) in lines.iter().enumerate() {
            glyphs.add_line(&style, line, TOP + i as f32 * LEADING, false);
        }
        let page = PageText::with_marked_hyphens(glyphs.glyphs(&style));
        let copied = copy_text(&[(&page, 0..page.char_count())]);
        assert_eq!(
            copied,
            "An internationalization of representation, extraordinarily."
        );
    }

    /// `n` words of many lengths, the first of them `mark`.
    fn any_words(rng: &mut Lcg, mark: &str, n: usize) -> String {
        let mut out = mark.to_string();
        for _ in 0..n {
            out.push(' ');
            out.push_str(rng.pick(&["a", "of", "some", "words", "together", "considerably"]));
        }
        out
    }

    /// A table, and captions over and under it or neither. Its header has
    /// `mark` in it.
    fn any_table(rng: &mut Lcg, mark: &str) -> String {
        let rows = rng.pick(&[1, 2, 3, 5, 12, 40]);
        let words = rng.pick(&[0, 0, 3, 12, 60]);
        // Wide enough for a page of its own on some paper.
        let columns = rng.pick(&[2, 2, 3, 6]);
        let wide = if columns == 6 {
            "incomprehensible"
        } else {
            "cell"
        };
        let mut out = "<table>".to_string();
        if rng.one_in(3) {
            out.push_str(&format!("<caption>{}</caption>", any_words(rng, "Over", 4)));
        }
        if rng.one_in(2) {
            let cells = "<th>Head</th>".repeat(columns - 1);
            out.push_str(&format!("<tr><th>{mark}</th>{cells}</tr>"));
        }
        for _ in 0..rows {
            let cells = format!("<td>{wide}</td>").repeat(columns - 1);
            let n = rng.below(words + 1);
            out.push_str(&format!(
                "<tr><td>{}</td>{cells}</tr>",
                any_words(rng, "Row", n)
            ));
        }
        out.push_str("</table>");
        if rng.one_in(3) {
            out.push_str(&format!(
                "<p class=\"caption\">{}</p>",
                any_words(rng, "Under", 6)
            ));
        }
        out
    }

    /// Anything a page may hold; `n` tells its marks from others'.
    fn any_block(rng: &mut Lcg, n: usize, depth: usize) -> String {
        match rng.below(if depth < 2 { 12 } else { 6 }) {
            0..=2 => {
                let words = rng.pick(&[3, 20, 60, 150]);
                let dir = if rng.one_in(8) { " dir=\"rtl\"" } else { "" };
                format!("<p{dir}>{}</p>", any_words(rng, "Text", words))
            }
            3 => format!(
                "<pre>{}</pre>",
                "a line of code\n".repeat(1 + rng.below(30))
            ),
            4 => any_table(rng, &format!("Q{n}q")),
            5 => {
                let image = rng.pick(&["20", "60", "200", "250", "600"]);
                let caption = |rng: &mut Lcg, mark| match rng.below(3) {
                    0 => format!("<figcaption>{}</figcaption>", any_words(rng, mark, 9)),
                    _ => String::new(),
                };
                let (over, under) = (caption(rng, "Over"), caption(rng, "Under"));
                let under = if over.is_empty() {
                    under
                } else {
                    String::new()
                };
                format!("<figure>{over}<img src=\"{image}.png\"/>{under}</figure>")
            }
            6..=8 => {
                let level = 1 + rng.below(4);
                // Now and then taller than a page.
                let words = rng.pick(&[1, 1, 1, 4, 4, 12, 12, 12, 200]);
                format!("<h{level}>{}</h{level}>", any_words(rng, "Title", words))
            }
            kind => {
                let mut inner = String::new();
                for i in 0..1 + rng.below(3) {
                    let block = any_block(rng, 10 * n + i, depth + 1);
                    inner.push_str(&match kind {
                        9 | 10 => format!("<li>{block}</li>"),
                        _ => block,
                    });
                }
                match kind {
                    9 => format!("<ul>{inner}</ul>"),
                    10 => format!("<ol>{inner}</ol>"),
                    _ => format!("<blockquote>{inner}</blockquote>"),
                }
            }
        }
    }

    fn any_document(rng: &mut Lcg) -> String {
        let blocks = 1 + rng.below(9);
        let mut out = String::new();
        for n in 1..=blocks {
            out.push_str(&any_block(rng, n, 0));
        }
        if rng.one_in(3) {
            let words = rng.pick(&[10, 120]);
            out.push_str(&format!(
                "<p>Noted.<a epub:type=\"noteref\" href=\"#n\">1</a></p>\
                 <aside epub:type=\"footnote\" id=\"n\"><p>{}</p></aside>",
                any_words(rng, "Note", words)
            ));
        }
        out
    }

    /// What holds for the pages of any document, on small and large paper.
    ///
    /// `NOIDO_SEEDS=0..5000` runs those documents instead, by hand.
    #[test]
    fn random_documents_break_over_pages_by_the_rules() {
        let papers = [
            ("small", Style::from(&smallest(11.0))),
            ("Pocketbook", Style::pocketbook()),
            ("A4", Style::from(&Typography::a4())),
        ];
        let mut seen = [0; 5];
        let mut led = 0;
        let seeds = seeds(0..90);
        for seed in seeds.clone() {
            let mut rng = Lcg::of_seed(seed);
            let (paper, style) = &papers[(seed % 3) as usize];
            let body = any_document(&mut rng);
            let case = format!("seed {seed}, {paper} paper: {body}");
            let html = format!(
                "<html xmlns=\"http://www.w3.org/1999/xhtml\" \
                 xmlns:epub=\"http://www.idpf.org/2007/ops\"><head><title>t</title></head>\
                 <body>{body}</body></html>"
            );
            let x = noido_blocks::xhtml::parse(html.as_bytes()).unwrap();
            let mut images = Images::of_heights(&[20, 60, 200, 250, 600]);
            let parts = [Content::Blocks(&x.tree, None)];
            HEADINGS.take();
            let set = super::set_parts(style, &parts, Lang::English, &mut images);
            led += check_headings(style, &set, &HEADINGS.take(), &case);
            for (seen, now) in seen.iter_mut().zip(check_pages(style, &set, &case)) {
                *seen += now;
            }
        }
        let kinds = ["broken text", "headings", "captions", "headers", "sideways"];
        for (kind, n) in kinds.iter().zip(seen) {
            assert!(n > 0 || seeds.end - seeds.start < 90, "no {kind} at all");
        }
        assert!(
            led > 0 || seeds.end - seeds.start < 90,
            "none under headings"
        );
    }

    #[test]
    fn headings_take_the_room_that_was_calculated_in_documents() {
        let papers = [Style::pocketbook(), Style::from(&Typography::a4())];
        let seeds = seeds(0..30);
        let mut seen = 0;
        for seed in seeds.clone() {
            let rng = &mut Lcg::of_seed(seed);
            let style = &papers[(seed % 2) as usize];
            let mut body = String::new();
            for n in 0..6 {
                for _ in 0..1 + rng.below(3) {
                    let level = 1 + rng.below(4);
                    let words = rng.pick(&[1, 4, 12, 30]);
                    body.push_str(&format!(
                        "<h{level}>{}</h{level}>",
                        any_words(rng, "Title", words)
                    ));
                }
                body.push_str(&if rng.one_in(2) {
                    any_table(rng, &format!("Q{n}q"))
                } else {
                    let image = rng.pick(&["60", "250", "600"]);
                    format!(
                        "<figure><img src=\"{image}.png\"/><figcaption>Under</figcaption></figure>"
                    )
                });
            }
            let html = format!(
                "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>t</title></head>\
                 <body>{body}</body></html>"
            );
            let x = noido_blocks::xhtml::parse(html.as_bytes()).unwrap();
            let mut images = Images::of_heights(&[60, 250, 600]);
            let parts = [Content::Blocks(&x.tree, None)];
            HEADINGS.take();
            let set = super::set_parts(style, &parts, Lang::English, &mut images);
            let case = format!("seed {seed}: {body}");
            seen += check_headings(style, &set, &HEADINGS.take(), &case);
        }
        assert!(seen > 50 || seeds.end - seeds.start < 30, "only {seen}");
    }

    /// Checks that the headings over each figure and table take the room that
    /// was calculated for them, where nothing else is over them on the page;
    /// how many that was.
    fn check_headings(
        style: &Style,
        set: &SetBook,
        rooms: &[(usize, usize, f32)],
        case: &str,
    ) -> usize {
        let part = &set.parts[0];
        let mut seen = 0;
        for &(i, first, room) in rooms {
            let opens = |flow| part.placed.iter().find(|at| at.flow == flow);
            let (Some(at), Some(own)) = (opens(first), opens(i)) else {
                continue;
            };
            // A caption that has no room beside it is on a page before.
            if at.page != own.page {
                continue;
            }
            let over: Vec<&Placed> = (part.placed.iter())
                .filter(|p| p.page == at.page && p.flow < first)
                .collect();
            if over.iter().any(|p| !is_heading(&part.paras[p.flow].role)) {
                continue;
            }
            if over.is_empty() {
                assert!(room == 0.0, "{i} is without its headings, {case}");
                continue;
            }
            let last = over[over.len() - 1];
            let height = match part.paras[last.flow].role {
                Role::Figure { height, .. } => height,
                _ => part.set[last.flow][last.line].height,
            };
            // A tall one may have more lines there, if there is room to spare.
            if opens(over[0].flow).unwrap().page < at.page {
                continue;
            }
            seen += 1;
            // The space after the last, and that over a caption.
            let mut real = last.y + height - style.top + style.leading / 2.0;
            if first < i {
                real = at.y - style.top;
            }
            // At the edge of a quote, the space before is less than calculated,
            // so a heading may also fit that wasn't counted.
            // That over the figure or table itself is not in `real`.
            let under = if first < i { first + 1 } else { i };
            let edges = part.paras[over[0].flow + 1..under].iter();
            let edges = edges.filter(|p| p.quote_edge).count();
            let least = room - edges as f32 * style.leading / 2.0;
            let as_calculated = |real: f32| (least - 0.05..room + 0.05).contains(&real);
            // On a page of few lines, one may stay and a caption go on.
            let quoted = part.paras[over[0].flow + 1..=i]
                .iter()
                .any(|p| p.quote_edge);
            let end = style.top + real;
            let uncounted = room == 0.0
                || (over.iter().filter(|p| p.line == 0)).any(|p| as_calculated(end - p.y));
            if real > room + 0.05 && uncounted && (quoted || style.lines <= 10) {
                continue;
            }
            assert!(as_calculated(real), "{real} over {i}, not {room}, {case}");
        }
        seen
    }

    /// Checks the pages of the only part of `set`; how many paragraphs broken
    /// over pages, headings, captions, repeated headers and sideways tables
    /// that was.
    fn check_pages(style: &Style, set: &SetBook, case: &str) -> [usize; 5] {
        let part = &set.parts[0];
        let mut seen = [0; 5];

        let lines: Vec<(usize, usize)> = part.placed.iter().map(|at| (at.flow, at.line)).collect();
        let each = (part.set.iter().enumerate())
            .flat_map(|(flow, lines)| (0..lines.len()).map(move |line| (flow, line)));
        assert_eq!(lines, each.collect::<Vec<_>>(), "every line once, {case}");
        assert!(
            part.placed.is_sorted_by_key(|at| at.page),
            "in order, {case}"
        );

        let texts: Vec<String> = (set.pages.iter())
            .map(|page| page.glyphs(style).into_iter().map(|g| g.text).collect())
            .collect();
        let column = style.column();
        for page in 0..set.pages.len() {
            let on: Vec<&Placed> = part.placed.iter().filter(|at| at.page == page).collect();
            assert!(!on.is_empty(), "page {page} is empty, {case}");
            for (n, at) in on.iter().enumerate() {
                for other in &on[..n] {
                    let apart = apart(text_box(part, other), text_box(part, at));
                    assert!(apart, "page {page}: {other:?} and {at:?} overlap, {case}");
                }
            }
            for at in on {
                let height = match part.paras[at.flow].role {
                    Role::Figure { height, .. } => height,
                    _ => part.set[at.flow][at.line].height,
                };
                let end = if part.turned[at.flow] {
                    style.measure
                } else {
                    style.top + column
                };
                assert!(
                    at.y + height <= end + 0.05,
                    "page {page}: {} below {end}, line {} of {}, {case}",
                    at.y + height,
                    at.line,
                    at.flow
                );
            }
        }

        let pages_of = |flow: usize| -> Vec<usize> {
            let of = part.placed.iter().filter(|at| at.flow == flow);
            of.map(|at| at.page).collect()
        };
        for (i, para) in part.paras.iter().enumerate() {
            let pages = pages_of(i);
            let (Some(&first), Some(&last)) = (pages.first(), pages.last()) else {
                continue;
            };
            let on = |page| pages.iter().filter(|p| **p == page).count();
            match para.role {
                Role::Body { .. } | Role::Code if first < last => {
                    seen[0] += 1;
                    assert!(on(first) > 1 && on(last) > 1, "{i} on {pages:?}, {case}");
                }
                Role::Heading(_) => {
                    let next = (i + 1..part.paras.len()).find(|&j| !part.set[j].is_empty());
                    let Some(next) = next.filter(|&j| !part.paras[j].new_page) else {
                        continue;
                    };
                    let role = &part.paras[next].role;
                    if part.turned[next] || !matches!(role, Role::Body { .. } | Role::Code) {
                        continue;
                    }
                    let height: f32 = part.set[i].iter().map(|l| l.height).sum();
                    if height + 5.0 * style.leading <= column {
                        seen[1] += 1;
                        assert_eq!(pages_of(next)[0], last, "heading {i}, {case}");
                    }
                }
                Role::Table(_) => {
                    seen[4] += usize::from(part.turned[i]);
                    // On a page of few lines, a header is too tall to repeat.
                    if first == last || style.lines <= 10 {
                        continue;
                    }
                    let words = &para.text.string;
                    let mark = words.find('Q').zip(words.find('q'));
                    let Some(mark) = mark.map(|(from, to)| &words[from..=to]) else {
                        continue;
                    };
                    for (page, text) in texts.iter().enumerate().take(last + 1).skip(first) {
                        seen[3] += 1;
                        assert!(text.contains(mark), "{mark} on page {page}, {case}");
                    }
                }
                // On a page of few lines, a row has no room beside it.
                Role::Caption { .. } if part.set[i].len() <= 2 && style.lines > 10 => {
                    let owns = |j: usize| {
                        matches!(part.paras[j].role, Role::Figure { .. } | Role::Table(_))
                    };
                    let over = i > 0 && owns(i - 1);
                    let under = i + 1 < part.paras.len() && owns(i + 1);
                    let near = |j: usize| part.paras.get(j).is_some_and(|p| is_caption(&p.role));
                    // Next to another caption, it may be of what is past that.
                    if near(i + 1) || i > 0 && near(i - 1) || !over && !under {
                        continue;
                    }
                    seen[2] += 1;
                    // Between two, it is of either.
                    let with_over = over && pages_of(i - 1).last() == Some(&first);
                    let with_under = under && pages_of(i + 1)[0] == last;
                    assert!(
                        first == last && (with_over || with_under),
                        "caption {i}, {case}"
                    );
                }
                _ => {}
            }
        }
        seen
    }

    /// The left, right, top and bottom of a line's text or image.
    fn text_box(part: &SetPart, at: &Placed) -> [f32; 4] {
        let line = &part.set[at.flow][at.line];
        let seen = line.glyphs.iter().filter(|g| !g.text.trim().is_empty());
        let (left, right) = seen.fold((f32::MAX, f32::MIN), |(left, right), g| {
            (left.min(g.x), right.max(g.x + g.advance))
        });
        [left, right, at.y, at.y + line.height]
    }

    /// Whether two boxes have nothing in common, but for rounding.
    fn apart(a: [f32; 4], b: [f32; 4]) -> bool {
        let beside = |from, to| a[to] <= b[from] + 0.05 || b[to] <= a[from] + 0.05;
        beside(0, 1) || beside(2, 3)
    }
}
