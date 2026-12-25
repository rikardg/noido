//! The links on the pages, as the links thread reads them: asked for once
//! per page when it shows, kept for the whole document (they are small).

use noido_core::{OutlineTree, PageNumbers};
use noido_engine::{Destination, Link, Rect};
use noido_render::{LinkReply, Linker, Transforms};

enum PageLinks {
    Unasked,
    Asked,
    Known(Vec<Link>),
}

/// How long a target flashes, in seconds.
pub const FLASH_SECONDS: f64 = 1.0;

/// The answer to [`Links::resolve`].
#[derive(Debug, PartialEq)]
pub enum Named {
    Found(Destination),
    Unknown(String),
    /// The file can't be read now, so there is no telling.
    Unreadable(String),
}

pub struct Links {
    linker: Option<Linker>,
    pages: Vec<PageLinks>,
    /// The target whose flash was asked for last.
    pending: Option<Destination>,
    /// The flash showing: its page, area and start time.
    flash: Option<(usize, Rect, f64)>,
    /// The named place whose answer is wanted.
    named: Option<String>,
    /// The pages' labels, once known; kept until a new version's arrive.
    pub numbers: PageNumbers,
    /// The outline, `None` until the first reply.
    pub outline: Option<OutlineTree>,
    /// A new outline replaced a different one since it was last asked.
    outline_changed: bool,
    /// The outline replies taken in since the linker was set.
    outline_replies: usize,
    /// The named-place replies taken in since the linker was set: one for
    /// every answer, whether it was the one wanted or not.
    #[cfg(test)]
    named_replies: usize,
}

impl Links {
    pub fn new(page_count: usize) -> Links {
        Links {
            linker: None,
            pages: unasked(page_count),
            pending: None,
            flash: None,
            named: None,
            numbers: PageNumbers::default(),
            outline: None,
            outline_changed: false,
            outline_replies: 0,
            #[cfg(test)]
            named_replies: 0,
        }
    }

    /// Whether a reply replaced the outline with a different one since the
    /// last call: marks made on the old one no longer mean anything.
    pub fn take_outline_changed(&mut self) -> bool {
        std::mem::take(&mut self.outline_changed)
    }

    /// How many outline replies came since the linker was set.
    #[cfg(test)]
    pub fn outline_replies(&self) -> usize {
        self.outline_replies
    }

    /// The named-place replies taken in since the linker was set, wanted or
    /// not.
    #[cfg(test)]
    pub fn named_replies(&self) -> usize {
        self.named_replies
    }

    /// Reads links with `linker` from now on, forgetting those known: a
    /// new version of the document has its own. The numbers and outline
    /// stay until the new version's replies.
    pub fn set_linker(&mut self, linker: Linker, page_count: usize) {
        let numbers = std::mem::take(&mut self.numbers);
        let outline = self.outline.take();
        *self = Links::new(page_count);
        self.numbers = numbers;
        self.outline = outline;
        linker.request_labels();
        linker.request_outline();
        self.linker = Some(linker);
    }

    /// Asks for `page`'s links unless they were asked for already.
    pub fn want(&mut self, page: usize) {
        let (Some(linker), Some(state)) = (&self.linker, self.pages.get_mut(page)) else {
            return;
        };
        if matches!(state, PageLinks::Unasked) {
            linker.request_links(page);
            *state = PageLinks::Asked;
        }
    }

    /// Flashes `target` once the links thread says where, replacing any
    /// flash showing or asked for.
    pub fn start_flash(&mut self, target: Destination) {
        self.flash = None;
        if let Some(linker) = &self.linker {
            linker.request_flash(target);
            self.pending = Some(target);
        }
    }

    /// Shows a flash that started at `now`, as if the links thread had
    /// said where.
    #[cfg(test)]
    pub fn show_flash(&mut self, page: usize, area: Rect, now: f64) {
        self.flash = Some((page, area, now));
    }

    /// Stops the flash showing, and forgets one asked for.
    pub fn stop_flash(&mut self) {
        self.flash = None;
        self.pending = None;
    }

    /// The flash showing at `now`: its page, area and opacity (1 fading to 0).
    pub fn flash(&self, now: f64) -> Option<(usize, Rect, f32)> {
        let (page, area, start) = self.flash?;
        let elapsed = now - start;
        (elapsed < FLASH_SECONDS).then(|| (page, area, (1.0 - elapsed / FLASH_SECONDS) as f32))
    }

    /// Forgets every page's links and asks for the outline again: a page
    /// turned, and links anywhere may point into it.
    pub fn forget_pages(&mut self) {
        for state in &mut self.pages {
            *state = PageLinks::Unasked;
        }
        if let Some(linker) = &self.linker {
            linker.request_outline();
        }
    }

    /// Takes in what the links thread sent; a flash starts at `now`. Gives
    /// the answer for the name asked for, once it comes. Links read before
    /// their page last turned (`transforms` says how it is now) are
    /// dropped.
    pub fn receive(&mut self, now: f64, transforms: &Transforms) -> Option<Named> {
        let Some(linker) = &self.linker else {
            return None;
        };
        let mut answer = None;
        while let Some(reply) = linker.try_recv() {
            match reply {
                LinkReply::Links {
                    page,
                    links,
                    transform,
                } => {
                    if transform != transforms.get(page) {
                        continue;
                    }
                    if let Some(state) = self.pages.get_mut(page) {
                        *state = PageLinks::Known(links);
                    }
                }
                LinkReply::Flash { target, area } => {
                    if self.pending == Some(target) {
                        self.pending = None;
                        self.flash = area.map(|area| (target.page, area, now));
                    }
                }
                LinkReply::Named { name, target } => {
                    #[cfg(test)]
                    {
                        self.named_replies += 1;
                    }
                    if self.named.as_ref() == Some(&name) {
                        self.named = None;
                        answer = Some(match target {
                            Ok(Some(target)) => Named::Found(target),
                            Ok(None) => Named::Unknown(name),
                            Err(_) => Named::Unreadable(name),
                        });
                    }
                }
                // Those there are stay while the file can't be read: once it
                // can, the watcher's new version is asked for its own.
                LinkReply::Labels(Err(_)) => {}
                LinkReply::Labels(Ok(labels)) => self.numbers = PageNumbers::new(labels),
                LinkReply::Outline(Err(_)) => self.outline_replies += 1,
                LinkReply::Outline(Ok(entries)) => {
                    self.outline_replies += 1;
                    match &mut self.outline {
                        Some(tree) => self.outline_changed |= !tree.replace(entries),
                        None => self.outline = Some(OutlineTree::new(entries)),
                    }
                }
            }
        }
        answer
    }

    /// Asks where the place named `name` is; [`Links::receive`] gives the
    /// answer. Replaces any name asked for before.
    pub fn resolve(&mut self, name: String) {
        if let Some(linker) = &self.linker {
            linker.request_named(name.clone());
            self.named = Some(name);
        }
    }

    /// Forgets the name asked for: its answer is no longer wanted.
    pub fn cancel_named(&mut self) {
        self.named = None;
    }

    /// The topmost link at page point (`x`, `y`) on `page`: the last one,
    /// in the document's order, with an area holding the point.
    pub fn at(&self, page: usize, x: f32, y: f32) -> Option<&Link> {
        let Some(PageLinks::Known(links)) = self.pages.get(page) else {
            return None;
        };
        links.iter().rev().find(|link| {
            link.areas
                .iter()
                .any(|a| (a.x..=a.x + a.width).contains(&x) && (a.y..=a.y + a.height).contains(&y))
        })
    }
}

fn unasked(page_count: usize) -> Vec<PageLinks> {
    (0..page_count).map(|_| PageLinks::Unasked).collect()
}

/// Whether a web link's `uri` may be opened: web and mail addresses only.
pub fn opens(uri: &str) -> bool {
    opened(uri).is_some()
}

/// The address a web link's `uri` opens, if it may: `uri` without the
/// spaces and control characters around it (as browsers drop them), for
/// web and mail addresses only.
pub fn opened(uri: &str) -> Option<&str> {
    let uri = trimmed(uri);
    let (scheme, _) = uri.split_once(':')?;
    ["http", "https", "mailto"]
        .iter()
        .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
        .then_some(uri)
}

/// `uri` without the spaces and control characters around it.
fn trimmed(uri: &str) -> &str {
    uri.trim_matches(|c: char| c <= ' ')
}

/// The most characters of a web link's address its tooltip shows.
const SHOWN_CHARS: usize = 200;

/// A web link's `uri` as its tooltip shows it: trimmed as it opens, then
/// cut after [`SHOWN_CHARS`] characters, with an ellipsis, if it is longer.
pub fn shown(uri: &str) -> std::borrow::Cow<'_, str> {
    let uri = trimmed(uri);
    match uri.char_indices().nth(SHOWN_CHARS) {
        Some((cut, _)) => format!("{}…", &uri[..cut]).into(),
        None => uri.into(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use noido_engine::{Document, EngineError, PdfBytes, PdfEngine, PixelRect, Rgba8Image, Size};

    use super::*;

    /// Two pages; the place named "a" is on page 1, "b" on page 0.
    #[derive(Clone)]
    struct Places;

    impl PdfEngine for Places {
        fn open(&self, _: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
            Ok(Box::new(Places))
        }
    }

    impl Document for Places {
        fn page_count(&self) -> usize {
            2
        }
        fn page_size(&self, _: usize) -> Result<Size, EngineError> {
            Ok(Size {
                width: 612.0,
                height: 792.0,
            })
        }
        fn render_tile(&self, _: usize, _: f32, _: PixelRect) -> Result<Rgba8Image, EngineError> {
            Err(EngineError::Render("not drawn".into()))
        }
        fn named_destination(&self, name: &str) -> Option<Destination> {
            let page = match name {
                "a" => 1,
                "b" => 0,
                _ => return None,
            };
            Some(Destination {
                page,
                x: None,
                y: None,
            })
        }
    }

    fn links() -> Links {
        let mut links = Links::new(2);
        let linker = Linker::start(
            Arc::new(Places),
            PdfBytes::default(),
            noido_render::Transforms::default(),
            Box::new(|| {}),
        );
        links.set_linker(linker, 2);
        links
    }

    /// A passing test never waits for it: it only stops a hang.
    const HANG: Duration = Duration::from_secs(30);

    /// How long a name that should not be answered gets to answer
    /// anyway: a reply would come at once, so this only catches a wrong
    /// one, and an expired limit is how the test waits.
    const QUIET: Duration = Duration::from_secs(1);

    /// Takes in replies until one gives an answer, or `limit` has passed.
    fn answer(links: &mut Links, limit: Duration) -> Option<Named> {
        let start = Instant::now();
        while start.elapsed() < limit {
            if let Some(named) = links.receive(0.0, &Transforms::default()) {
                return Some(named);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    fn found(page: usize) -> Option<Named> {
        Some(Named::Found(Destination {
            page,
            x: None,
            y: None,
        }))
    }

    #[test]
    fn a_named_place_is_found() {
        let mut links = links();
        links.resolve("a".into());
        assert_eq!(answer(&mut links, HANG), found(1));
    }

    #[test]
    fn an_unknown_name_says_so() {
        let mut links = links();
        links.resolve("nope".into());
        assert_eq!(
            answer(&mut links, HANG),
            Some(Named::Unknown("nope".into()))
        );
    }

    #[test]
    fn only_the_last_name_is_answered() {
        let mut links = links();
        links.resolve("a".into());
        links.resolve("b".into());
        assert_eq!(answer(&mut links, HANG), found(0));
        assert_eq!(answer(&mut links, QUIET), None);
    }

    #[test]
    fn a_cancelled_name_is_not_answered() {
        let mut links = links();
        links.resolve("a".into());
        links.cancel_named();
        assert_eq!(answer(&mut links, QUIET), None);
    }

    /// A page labelled "i", an entry "One" and a place "a", for as long as
    /// the file they are read from can be: none of them after.
    struct Shared(PdfBytes);

    impl PdfEngine for Shared {
        fn open(&self, bytes: PdfBytes) -> Result<Box<dyn Document>, EngineError> {
            Ok(Box::new(Shared(bytes)))
        }
    }

    impl Document for Shared {
        fn page_count(&self) -> usize {
            1
        }
        fn page_size(&self, _: usize) -> Result<Size, EngineError> {
            Places.page_size(0)
        }
        fn render_tile(&self, _: usize, _: f32, _: PixelRect) -> Result<Rgba8Image, EngineError> {
            Err(EngineError::Render("not drawn".into()))
        }
        fn named_destination(&self, name: &str) -> Option<Destination> {
            (self.0.readable() && name == "a").then_some(Destination {
                page: 0,
                x: None,
                y: None,
            })
        }
        fn outline(&self) -> Vec<noido_engine::OutlineEntry> {
            let one = noido_engine::OutlineEntry {
                title: "One".into(),
                target: None,
                open: true,
                children: Vec::new(),
            };
            self.0.readable().then_some(one).into_iter().collect()
        }
        fn page_labels(&self) -> Vec<Option<String>> {
            let label = self.0.readable().then(|| Some("i".to_owned()));
            label.into_iter().collect()
        }
    }

    /// The links of a [`Shared`] document whose labels and outline are
    /// known, and what breaks its file.
    fn shared() -> (Links, noido_engine::Breaker) {
        let mut links = Links::new(1);
        let breaker = shared_linker(&mut links);
        until(&mut links, |links| links.outline_replies() > 0);
        assert_known(&links);
        (links, breaker)
    }

    /// Has `links` read a [`Shared`] document of its own.
    fn shared_linker(links: &mut Links) -> noido_engine::Breaker {
        let (bytes, breaker) = PdfBytes::breakable(vec![0; 16]);
        let linker = Linker::start(
            Arc::new(Shared(PdfBytes::default())),
            bytes,
            Transforms::default(),
            Box::new(|| {}),
        );
        links.set_linker(linker, 1);
        breaker
    }

    /// Takes in replies until `done`.
    fn until(links: &mut Links, done: impl Fn(&Links) -> bool) {
        let start = Instant::now();
        while !done(links) {
            assert!(start.elapsed() < HANG, "no reply came");
            assert_eq!(links.receive(0.0, &Transforms::default()), None);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[track_caller]
    fn assert_known(links: &Links) {
        let outline = links.outline.as_ref().expect("no outline");
        assert!(!outline.is_empty(), "the outline was lost");
        assert_eq!(links.numbers.both(0).label, Some("i"));
    }

    #[test]
    fn the_outline_and_labels_stay_while_the_file_cannot_be_read() {
        let (mut links, breaker) = shared();
        breaker.break_now();
        // A page was turned: the outline is asked for again.
        links.forget_pages();
        links.linker.as_ref().unwrap().request_labels();
        links.linker.as_ref().unwrap().request_outline();
        until(&mut links, |links| links.outline_replies() > 2);
        assert_known(&links);
        assert!(!links.take_outline_changed());
        // Read again: the new version's own are asked for.
        shared_linker(&mut links);
        until(&mut links, |links| links.outline_replies() > 0);
        assert_known(&links);
    }

    #[test]
    fn a_name_is_not_unknown_for_a_file_that_cannot_be_read() {
        let (mut links, breaker) = shared();
        breaker.break_now();
        links.resolve("a".into());
        let named = answer(&mut links, HANG);
        assert_eq!(named, Some(Named::Unreadable("a".into())));
    }
}
