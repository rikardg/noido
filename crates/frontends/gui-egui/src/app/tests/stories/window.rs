//! A window of noido as the reader has it, opened the way noido opens one.

use std::ops::{Deref, DerefMut, Range};
use std::rc::Rc;

use noido_session::AnyEngine;
use noido_text::{Joined, PageText, Query, Span};

use super::*;
use crate::document::{self, Shared};
use crate::notes;
use crate::pane::Pane;
use crate::presets::PresetsFeed;
use crate::select;
use crate::single::Single;

/// Too low for a whole page, so that the words have to be scrolled to, and wide
/// enough for the cards of the notes to lie beside the page, which the driver
/// has at 150 %: on it they can cover the words.
const SIZE: Vec2 = vec2(1500.0, 600.0);

/// How far from the top of the view the words are brought that the reader is
/// to do something with: room for a note's icon and for the bar above them.
const ABOVE: f32 = 120.0;
/// The least room below them, so that a note's card shows.
const BELOW: f32 = 280.0;

/// How far off a shape may be from where it belongs, in points of the page.
const OFF: f32 = 0.6;

/// The least and the most opaque that a highlight may be, from 0 to 1: it is
/// to show, and so is the text under it.
const OPACITY: std::ops::RangeInclusive<f32> = 0.15..=0.8;

/// What a step gives: why it couldn't be done, if so.
pub(super) type Outcome<T = ()> = Result<T, String>;

/// Where noido finds and keeps what belongs to the reader.
pub(super) struct Places {
    pub(super) document: PathBuf,
    /// What is kept of the documents.
    pub(super) state: PathBuf,
    pub(super) settings: PathBuf,
}

/// noido with one window, and eframe's part in it.
pub(super) struct Window {
    screen: Screen,
    frame: eframe::Frame,
    /// Gone once the window has closed.
    single: Option<Single>,
    /// The file of the document.
    file: PathBuf,
    /// The document as the reader last saw it arrive.
    text: Rc<Text>,
    /// The notes that the steps have written, also before noido was last
    /// closed.
    pub(super) written: Vec<Written>,
    /// What [`look_through`](Self::look_through) has seen, until a step
    /// changes something.
    seen: Option<Vec<Mark>>,
}

/// A note that a step has written.
pub(super) struct Written {
    note: String,
    words: String,
    /// Which end of the words its icon stands at: the first (0) for a note
    /// right before them, the last (1) for that of a highlight on them.
    end: usize,
}

/// Something painted on a page, in points of the page.
#[derive(Clone)]
struct Mark {
    page: usize,
    area: Rect,
    /// That of a highlight. Nothing for the icon of a note, whose area is
    /// just its lower left corner.
    colour: Option<HighlightColour>,
}

impl Deref for Window {
    type Target = Screen;

    fn deref(&self) -> &Screen {
        &self.screen
    }
}

impl DerefMut for Window {
    fn deref_mut(&mut self) -> &mut Screen {
        &mut self.screen
    }
}

impl Hands for Window {
    /// Unlike in the other tests, nothing is waited for between frames. One
    /// that sends Close is followed by one that is told of it, and unless
    /// that says CancelClose, the app is told to end, and goes.
    fn frames(&mut self, count: usize, mut events: Vec<Event>) {
        for _ in 0..count {
            let Some(single) = &mut self.single else {
                return;
            };
            let closing = self.screen.closing;
            self.screen.commands.clear();
            let frame = &mut self.frame;
            self.screen.frame(std::mem::take(&mut events), |ui| {
                eframe::App::logic(single, ui.ctx(), frame);
                eframe::App::ui(single, ui, frame);
            });
            let commands = &self.screen.commands;
            if closing && !commands.contains(&egui::ViewportCommand::CancelClose) {
                eframe::App::on_exit(single);
                self.single = None;
                return;
            }
            self.screen.closing = commands.contains(&egui::ViewportCommand::Close);
        }
    }
}

impl Window {
    /// Starts noido on the document, as `main` does. Nothing is waited for.
    /// The steps before it have `written` these notes.
    pub(super) fn start(places: &Places, written: Vec<Written>) -> Outcome<Window> {
        let text = Rc::new(Text::read(&places.document)?);
        let mut screen = Screen::new("adwaita", SIZE, MAX_RENDER_SIDE as usize);
        screen.pictures = Some(HashMap::new());
        let ctx = screen.ctx.clone();
        let shared = Arc::new(Shared {
            settings: SettingsFeed::load(Some(SettingsFile::at(&places.settings))),
            store: Some(Store::at(&places.state)),
            presets: PresetsFeed::load(Some(noido_settings::PresetsFile::at(&places.settings))),
        });
        shared.presets.watch();
        let feeds = shared.feeds();
        let name = crate::shell::name_of(&places.document);
        let pane = Pane::opening(name, Activation::default(), None, None);
        let open_doc: crate::shell::OpenDoc = {
            let ctx = ctx.clone();
            Arc::new(move |path, real, target, viewport| {
                let app = document::open(path, real, target, &ctx, viewport, &shared)?;
                Ok(crate::with_recent(app, shared.store.as_ref(), real, None))
            })
        };
        let single = Single::open(
            &ctx,
            places.document.clone(),
            None,
            pane,
            open_doc,
            crate::shell::on_a_thread(),
            Box::new(|app| app),
        )
        .with_feeds(feeds);
        Ok(Window {
            screen,
            frame: eframe::Frame::_new_kittest(),
            single: Some(single),
            file: places.document.clone(),
            text,
            written,
            seen: None,
        })
    }

    /// Something is about to change in the window or the file.
    pub(super) fn changes(&mut self) {
        self.seen = None;
    }

    pub(super) fn has_closed(&self) -> bool {
        self.single.is_none()
    }

    /// The app, while its window is there with the document open.
    fn app(&self) -> Option<&NoidoApp> {
        self.single.as_ref()?.document().ok()?
    }

    /// [`app`](Self::app), which is there.
    fn open_app(&self) -> Outcome<&NoidoApp> {
        self.app().ok_or_else(|| "noido is closed".to_owned())
    }

    /// Waits for `what`, which is there when `done`.
    fn wait(&mut self, what: &str, mut done: impl FnMut(&Self, &NoidoApp) -> bool) -> Outcome {
        self.open_app()?;
        let came = self.comes(|w| w.app().is_none_or(|app| done(w, app)));
        self.open_app()?;
        came.then_some(())
            .ok_or_else(|| format!("waited {:?} for {what}", Self::UNTIL))
    }

    /// Waits until the document is open and its pages are drawn.
    pub(super) fn wait_open(&mut self) -> Outcome {
        let opened = |w: &Self| match w.single.as_ref().map(Single::document) {
            Some(Ok(app)) => app.is_some_and(|app| !app.drawn_pages.is_empty()),
            Some(Err(_)) | None => true,
        };
        let came = self.comes(opened);
        if let Some(Err(why)) = self.single.as_ref().map(Single::document) {
            return Err(why.to_owned());
        }
        came.then_some(())
            .ok_or_else(|| "the document never opened".to_owned())
    }

    /// Lets `seconds` of the clock of egui go by.
    pub(super) fn pass(&mut self, seconds: f64) {
        self.time += seconds;
        self.frames(1, vec![]);
    }

    /// Waits until the last change has been saved by itself.
    pub(super) fn wait_saved(&mut self) -> Outcome {
        let deadline = std::time::Instant::now() + Self::UNTIL;
        while std::time::Instant::now() < deadline {
            let session = &self.open_app()?.session;
            let pending = (session.store().zip(session.slot()))
                .is_none_or(|(store, slot)| store.pending(slot));
            if session.is_saved() && !pending {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            self.pass(0.25);
        }
        Err(format!(
            "waited {:?}, but the last change was never saved by itself",
            Self::UNTIL
        ))
    }

    /// Waits until nothing is being written for the document. Only a frame
    /// can have more written.
    pub(super) fn wait_written(&self) -> Outcome {
        let store = self.open_app()?.session.store();
        let written = store.is_none_or(|store| store.flush_within(Self::UNTIL));
        written
            .then_some(())
            .ok_or_else(|| "a save never ended".to_owned())
    }

    /// Waits until noido has looked for the highlights that may have moved.
    fn wait_found(&mut self) -> Outcome {
        self.wait("the search for moved highlights", |_, app| {
            !app.session.is_looking()
        })
    }

    /// Runs frames until the pages have been still for a few, and egui has
    /// nothing left to scroll by: at an end of the document that waits
    /// unseen, and would move the pages later.
    fn come_to_rest(&mut self) -> Outcome {
        const STILL: usize = 5;
        let (mut last, mut still) = (None, 0);
        self.wait("the pages to stand still", |w, app| {
            let scrolls = w.ctx.input(|i| i.is_scrolling());
            let now = app.last_scroll.map(|scroll| (scroll.offset, scroll.inner));
            let pages = Some((now, app.drawn_pages.clone()));
            still = if pages == last && !scrolls {
                still + 1
            } else {
                0
            };
            last = pages;
            still >= STILL
        })
    }

    /// The part of the window where the pages show.
    fn view(&self) -> Outcome<Rect> {
        let scroll = self.open_app()?.last_scroll;
        Ok(scroll.ok_or("no pages are shown")?.inner)
    }

    /// The document that is shown. An error if the file is another by now, as
    /// noido shows that at a moment that no step knows of.
    fn read(&self) -> Outcome<Rc<Text>> {
        self.open_app()?;
        if bytes_of(&self.file)?[..] != self.text.bytes[..] {
            return Err("the file has changed: `see` what is new in it first".to_owned());
        }
        Ok(self.text.clone())
    }

    /// Waits until the document that is shown is the one in the file, which is
    /// to have `words`, and until the pages in view are painted from it. What
    /// they are to look like is made before the wait: a `quit at once` is to
    /// come while noido still looks for the highlights in the new text.
    pub(super) fn see(&mut self, words: &str) -> Outcome {
        self.open_app()?;
        let text = Rc::new(Text::read(&self.file)?);
        text.find(words)?;
        let mut pictures = HashMap::new();
        self.paints(&text, &mut pictures);
        self.wait("the file as it is now to be shown", |_, app| {
            let shown = app.source.as_ref().map(|source| &source.bytes[..]);
            shown == Some(&text.bytes[..])
        })?;
        self.wait("pages painted from the file as it is now", |w, _| {
            w.paints(&text, &mut pictures)
        })?;
        self.text = text;
        Ok(())
    }

    /// Whether the picture on every page in view is that of `text`. `pictures`
    /// has those made for it so far, by page and size.
    fn paints(
        &self,
        text: &Text,
        pictures: &mut HashMap<(usize, [usize; 2]), Option<Vec<Color32>>>,
    ) -> bool {
        let Some(app) = self.app() else {
            return false;
        };
        let mut all = !app.drawn_pages.is_empty();
        for (page, rect, _) in &app.drawn_pages {
            // A page fades in over what was there before.
            let opaque = |mesh: &egui::Mesh| mesh.vertices.iter().all(|v| v.color.a() == 255);
            let on_top = self.painted_images().rev().find(|(_, at)| same(*at, *rect));
            let picture = on_top.filter(|(mesh, _)| opaque(mesh));
            let known = self.pictures.as_ref().expect("the window keeps them");
            let picture = picture.and_then(|(mesh, _)| known.get(&mesh.texture_id));
            all &= picture.is_some_and(|picture| {
                let made = pictures.entry((*page, picture.size));
                let made = made.or_insert_with(|| text.picture(*page, picture.size));
                made.as_ref() == Some(&picture.pixels)
            });
        }
        all
    }

    /// Where `area` of `page` is in the window, if that page is drawn.
    fn place_of(&self, page: usize, area: noido_text::Rect) -> Option<Rect> {
        let app = self.app()?;
        let (_, rect, _) = app.drawn_pages.iter().find(|(p, ..)| *p == page)?;
        let scale = rect.width() / self.text.sizes.get(page)?.width;
        Some(Rect::from_min_size(
            rect.min + vec2(area.x, area.y) * scale,
            vec2(area.width, area.height) * scale,
        ))
    }

    /// Where the lines of `found` are in the window. Empty if a page of it
    /// isn't drawn.
    fn lines(&self, text: &Text, found: Span) -> Vec<Rect> {
        let areas = text.areas(found);
        let places = areas.iter().map(|(page, area)| self.place_of(*page, *area));
        places.collect::<Option<_>>().unwrap_or_default()
    }

    /// Goes to `words` if they aren't well in view, and waits until noido has
    /// their text too. Gives the text of the document, where the words are in
    /// it, and their lines in the window.
    fn go_to(&mut self, words: &str) -> Outcome<(Rc<Text>, Span, Vec<Rect>)> {
        // Else they could go while they are looked at.
        self.come_to_rest()?;
        let text = self.read()?;
        let found = text.find(words)?;
        let first = text.areas(found)[0];
        // The height of a page or more at a time: it is there before long.
        for _ in 0..1000 {
            let view = self.view()?;
            let lines = self.lines(&text, found);
            let here = lines.iter().copied().reduce(Rect::union);
            let by = match here {
                Some(here) if here.top() < view.top() + ABOVE => here.top() - view.top() - ABOVE,
                Some(here) if here.bottom() > view.bottom() - BELOW => {
                    here.top() - view.top() - ABOVE
                }
                Some(_) => 0.0,
                None => {
                    let drawn = self.open_app()?.drawn_pages.first().map(|(page, ..)| *page);
                    let back = drawn.is_some_and(|page| page > first.0);
                    view.height() * if back { -0.8 } else { 0.8 }
                }
            };
            let before = self.open_app()?.last_scroll.map(|scroll| scroll.offset);
            if by != 0.0 {
                self.scroll(by)?;
            }
            let after = self.open_app()?.last_scroll.map(|scroll| scroll.offset);
            if before != after {
                continue;
            }
            // There, or as near as the ends of the document allow.
            if here.is_some_and(|here| view.contains_rect(here)) {
                let pages = found.start.0..=found.end.0;
                self.wait("the text of the page", |_, app| {
                    let texts = app.session.texts();
                    let known = |page| matches!(texts.get(page), PageTextState::Known(_));
                    pages.clone().all(known)
                })?;
                // What is drawn on it follows in the next frame.
                self.come_to_rest()?;
                return Ok((text, found, lines));
            }
            break;
        }
        Err(format!("couldn't scroll to the words: {words}"))
    }

    /// [`go_to`](Self::go_to), and lets go of what is selected: its handles
    /// would take a press beside them. The bar of a selection out of view only
    /// shows once the pages are there.
    fn go_to_work(&mut self, words: &str) -> Outcome<(Rc<Text>, Span, Vec<Rect>)> {
        self.leave_selection()?;
        let there = self.go_to(words)?;
        self.leave_selection()?;
        Ok(there)
    }

    /// Scrolls the pages by `by` points and waits until they stand still.
    fn scroll(&mut self, by: f32) -> Outcome {
        let at = self.free_spot(|_| true)?;
        let source = egui::MouseWheelSource::Trackpad;
        let turned = wheel(egui::MouseWheelUnit::Point, -by, source);
        self.frames(1, vec![Event::PointerMoved(at), turned]);
        self.come_to_rest()
    }

    /// Whether the pages are what is at `at`, and not a card or a bar.
    fn is_free(&self, at: egui::Pos2) -> bool {
        let layer = self.ctx.layer_id_at(at);
        layer.is_some_and(|layer| layer.order == egui::Order::Background)
    }

    /// A point of the view with only the pages under it, and for which `is`
    /// holds.
    fn free_spot(&self, is: impl Fn(egui::Pos2) -> bool) -> Outcome<egui::Pos2> {
        let view = self.view()?.shrink(12.0);
        let step = |n: i32| f32::from(u8::try_from(n).expect("few steps")) / 20.0;
        let mut points = (0..=20).flat_map(|y| (0..=20).map(move |x| vec2(step(x), step(y))));
        points
            .find_map(|at| {
                let at = view.min + at * view.size();
                (self.is_free(at) && is(at)).then_some(at)
            })
            .ok_or_else(|| "something covers the pages".to_owned())
    }

    /// Checks that the reader can get at `at`, where the words are.
    fn can_reach(&self, at: egui::Pos2) -> Outcome {
        self.is_free(at)
            .then_some(())
            .ok_or_else(|| "something covers the words".to_owned())
    }

    /// Goes on until a click can't be one half of a double click.
    fn past_double_click(&mut self) {
        self.pass(1.0);
    }

    /// Closes the bar at the selection, if it is there.
    fn leave_selection(&mut self) -> Outcome {
        if self.swatch().is_some() {
            self.press(egui::Key::Escape, Modifiers::NONE);
            self.wait("the selection to go", |w, _| w.swatch().is_none())?;
        }
        Ok(())
    }

    /// The yellow button in the bar at the selection: those on the cards are
    /// smaller.
    fn swatch(&self) -> Option<Rect> {
        let yellow = select::swatch_colour(HighlightColour::Yellow);
        self.painted_shapes().find_map(|shape| match shape {
            egui::Shape::Circle(c) if c.fill == yellow && c.radius == select::SWATCH_RADIUS => {
                Some(Rect::from_center_size(
                    c.center,
                    Vec2::splat(2.0 * c.radius),
                ))
            }
            _ => None,
        })
    }

    /// Clicks in the middle of what `find` finds, once it is there and stays
    /// where it is.
    fn click_when_there(&mut self, what: &str, find: impl Fn(&Self) -> Option<Rect>) -> Outcome {
        let mut last = None;
        self.wait(what, |w, _| {
            let now = find(w);
            let stays = now.is_some() && now == last;
            last = now;
            stays
        })?;
        let at = last.expect("it is there").center();
        self.past_double_click();
        self.click(at);
        Ok(())
    }

    /// Selects `words` by dragging over them, and highlights them.
    pub(super) fn highlight(&mut self, words: &str) -> Outcome {
        let (text, found, _) = self.go_to_work(words)?;
        let (from, to) = (self.edge(&text, found, 0)?, self.edge(&text, found, 1)?);
        self.can_reach(from)?;
        self.can_reach(to)?;
        self.past_double_click();
        self.modifiers = Modifiers::SHIFT;
        self.drag(from, to - from);
        self.modifiers = Modifiers::NONE;
        self.click_when_there("a bar with colours at the selection", Self::swatch)
    }

    /// Just inside the first (0) or the last (1) character of `found`, at
    /// its outer edge.
    fn edge(&self, text: &Text, found: Span, end: usize) -> Outcome<egui::Pos2> {
        let ((page, from), (last, to)) = (found.start, found.end);
        let (page, char) = [(page, from), (last, to - 1)][end];
        let glyph = text.pages[page].glyph_bounds(char);
        let place = glyph.and_then(|glyph| self.place_of(page, glyph));
        let place = place.ok_or("the words aren't drawn")?;
        let inside = place.width() * 0.1;
        let x = [place.left() + inside, place.right() - inside][end];
        Ok(pos2(x, place.center().y))
    }

    /// Opens the note of the highlight on `words`, and types `note`.
    pub(super) fn write_note_on(&mut self, words: &str, note: &str) -> Outcome {
        let (_, _, lines) = self.go_to_work(words)?;
        let at = lines[0].center();
        self.can_reach(at)?;
        self.past_double_click();
        self.click(at);
        // The bar's own: a note can have the same text.
        self.click_when_there("a bar at the highlight", |w| {
            w.swatch().and_then(|_| w.text_rect("Note"))
        })?;
        self.type_note(note)?;
        // A note that is there is written on.
        let there = |w: &&mut Written| w.end == 1 && w.words == words;
        match self.written.iter_mut().find(there) {
            Some(there) => there.note.push_str(note),
            None => self.written.push(Written {
                note: note.to_owned(),
                words: words.to_owned(),
                end: 1,
            }),
        }
        Ok(())
    }

    /// Writes `note` right before `words`.
    pub(super) fn write_note_before(&mut self, words: &str, note: &str) -> Outcome {
        let (text, found, _) = self.go_to_work(words)?;
        let at = self.edge(&text, found, 0)?;
        self.can_reach(at)?;
        self.past_double_click();
        self.press(egui::Key::N, Modifiers::NONE);
        self.click(at);
        self.type_note(note)?;
        self.written.push(Written {
            note: note.to_owned(),
            words: words.to_owned(),
            end: 0,
        });
        Ok(())
    }

    /// Types `note` once the card takes it.
    fn type_note(&mut self, note: &str) -> Outcome {
        self.wait("a card to write in", |w, _| w.text_cursor.is_some())?;
        for letter in note.chars() {
            self.typed(&letter.to_string());
        }
        Ok(())
    }

    /// Clicks beside the text, which ends the writing.
    pub(super) fn finish_note(&mut self) -> Outcome {
        if self.text_cursor.is_none() {
            return Err("no note is being written".to_owned());
        }
        let pages = self.open_app()?.drawn_pages.clone();
        // In the margin of a page.
        let beside = |at: egui::Pos2| {
            let margin = |rect: &Rect| rect.contains(at) && at.x < rect.left() + 50.0;
            pages.iter().any(|(_, rect, _)| margin(rect))
        };
        let at = self.free_spot(beside)?;
        self.past_double_click();
        self.click(at);
        self.wait("the note to close", |w, _| w.text_cursor.is_none())
    }

    pub(super) fn read_on_to(&mut self, words: &str) -> Outcome {
        self.go_to(words).map(|_| ())
    }

    pub(super) fn expect_reading_at(&mut self, words: &str) -> Outcome {
        self.come_to_rest()?;
        let text = self.read()?;
        let lines = self.lines(&text, text.find(words)?);
        let view = self.view()?;
        let shows = lines.iter().any(|line| view.contains_rect(*line));
        shows
            .then_some(())
            .ok_or_else(|| "no whole line of the words is on the part that is shown".to_owned())
    }

    /// Goes through the document and compares what is painted in the colour
    /// of a highlight with where `words` are.
    pub(super) fn expect_highlights(&mut self, words: &[String]) -> Outcome {
        let text = self.read()?;
        let found: Vec<Span> = (words.iter())
            .map(|words| text.find(words))
            .collect::<Result<_, _>>()?;
        let mut painted = self.look_through()?;
        let icons = painted.extract_if(.., |mark| mark.colour.is_none());
        let icons: Vec<Mark> = icons.collect();
        let mut wrong = Vec::new();
        for (words, found) in words.iter().zip(&found) {
            for (page, area) in text.areas(*found) {
                let here = |mark: &Mark| mark.page == page && same(mark.area, on_page(area));
                match painted.iter().position(here).map(|at| painted.remove(at)) {
                    // The steps use no other.
                    Some(mark) if mark.colour == Some(HighlightColour::Yellow) => {}
                    Some(mark) => {
                        let colour = mark.colour.map(select::colour_name).unwrap_or_default();
                        wrong.push(format!("highlighted in {colour}, not in Yellow: {words}"));
                    }
                    None => wrong.push(format!("not highlighted: {words}")),
                }
            }
        }
        for mark in painted {
            let under = text.words_under(mark.page, mark.area);
            wrong.push(format!("highlighted on page {}: {under}", mark.page + 1));
        }
        wrong.extend(self.notes_of_no_step(&text, icons)?);
        wrong.dedup();
        wrong
            .is_empty()
            .then_some(())
            .ok_or_else(|| wrong.join("\n    "))
    }

    /// What is wrong with `icons`, all there are: each is to be that of one
    /// note that a step has written, at its place.
    fn notes_of_no_step(&self, text: &Text, mut icons: Vec<Mark>) -> Outcome<Vec<String>> {
        for written in &self.written {
            let corner = text.corner(text.find(&written.words)?, written.end);
            let here = |mark: &Mark| is_near(mark, corner);
            if let Some(at) = icons.iter().position(here) {
                icons.remove(at);
            }
        }
        let wrong = icons.iter().map(|icon| {
            let (page, after) = (icon.page + 1, text.words_after(icon.page, icon.area.min));
            format!("a note on page {page} that no step has written there, before: {after}")
        });
        Ok(wrong.collect())
    }

    /// Every highlight and every icon of a note that the reader can see,
    /// going through the document from its start to its end.
    fn look_through(&mut self) -> Outcome<Vec<Mark>> {
        if let Some(seen) = &self.seen {
            return Ok(seen.clone());
        }
        self.wait_found()?;
        self.come_to_rest()?;
        let down = (self.open_app()?.last_scroll).map_or(0.0, |scroll| scroll.offset.y);
        self.scroll(-down)?;
        let mut seen = Vec::new();
        loop {
            // Without the text of a page nothing is painted on it.
            let has_text = |app: &NoidoApp| {
                let mut drawn = app.drawn_pages.iter();
                drawn.all(|(p, ..)| matches!(app.session.texts().get(*p), PageTextState::Known(_)))
            };
            if !has_text(self.open_app()?) {
                self.wait("the text of the pages", |_, app| has_text(app))?;
                self.come_to_rest()?;
            }
            add_unseen(&mut seen, self.marks()?);
            let before = self.open_app()?.last_scroll.map(|scroll| scroll.offset);
            // Less than a whole view, so that every line with an icon over it
            // is wholly in view at one of the stops.
            self.scroll(self.view()?.height() * 0.85)?;
            if before == self.open_app()?.last_scroll.map(|scroll| scroll.offset) {
                self.seen = Some(seen.clone());
                return Ok(seen);
            }
        }
    }

    /// The highlights and the icons of notes that show in the last frame.
    fn marks(&self) -> Outcome<Vec<Mark>> {
        let pages = &self.open_app()?.drawn_pages;
        let on_page = |rect: Rect, colour| {
            // The corner for an icon, which can reach over the page.
            let (page, on, _) =
                (pages.iter()).find(|(_, on, _)| on.contains(rect.left_bottom()))?;
            let scale = on.width() / self.text.sizes.get(*page)?.width;
            let in_points = |at: egui::Pos2| ((at - on.min) / scale).to_pos2();
            let area = Rect::from_min_max(in_points(rect.min), in_points(rect.max));
            Some(Mark {
                page: *page,
                area,
                colour,
            })
        };
        let icons: Vec<(usize, Rect)> = self.note_icons().collect();
        let mut marks = Vec::new();
        for (nth, icon) in &icons {
            let corner = Rect::from_min_max(icon.left_bottom(), icon.left_bottom());
            // That of another note at the same place leaves less than half.
            if self.shows(*nth, *icon) > 0.1 {
                marks.extend(on_page(corner, None));
            }
        }
        for (nth, shape) in self.painted_shapes().enumerate() {
            let egui::Shape::Rect(r) = shape else {
                continue;
            };
            // An icon has the colour of its highlight.
            let is_icon = |(_, icon): &(usize, Rect)| *icon == r.rect.expand(1.0);
            let Some(colour) = colour_of(r.fill).filter(|_| !icons.iter().any(is_icon)) else {
                continue;
            };
            let opacity = f32::from(r.fill.a()) / 255.0;
            if opacity <= *OPACITY.end() && opacity * self.shows(nth, r.rect) >= *OPACITY.start() {
                marks.extend(on_page(r.rect, Some(colour)));
            }
        }
        Ok(marks)
    }

    /// How much of `rect`, which is what the shape `nth` fills, comes through
    /// what was painted over it, from 0 to 1. The better half counts: the icon
    /// of a note stands over the line before its own.
    fn shows(&self, nth: usize, rect: Rect) -> f32 {
        let along = (1_u8..10).map(|n| rect.left() + rect.width() * f32::from(n) / 10.0);
        let through = along.map(|x| self.comes_through(nth, pos2(x, rect.center().y)));
        let mut through: Vec<f32> = through.collect();
        through.sort_by(f32::total_cmp);
        through[through.len() / 2]
    }

    /// Checks that the icon of the note `note`, which a step has written,
    /// stands at `words`, where it belongs for how it was written, that its
    /// card has that text, and that there are no notes but those of the steps.
    pub(super) fn expect_note(&mut self, note: &str, words: &str) -> Outcome {
        let written = self.written.iter().find(|written| written.note == note);
        let Some(end) = written.map(|written| written.end) else {
            return Err(format!("no step has written the note: {note}"));
        };
        self.wait_found()?;
        let (text, found, _) = self.go_to(words)?;
        let corner = text.corner(found, end);
        let icons = self.marks()?;
        let here = |mark: &Mark| mark.colour.is_none() && is_near(mark, corner);
        if !icons.iter().any(here) {
            return Err("no note is at the words".to_owned());
        }
        let place = (self.place_of(corner.0, corner.1)).ok_or("the words aren't drawn")?;
        let mut icons = self.note_icons();
        if !icons.any(|(_, icon)| {
            let off = icon.left_bottom() - place.min;
            off.abs().max_elem() < 2.0 * OFF && self.has_card(icon, note)
        }) {
            let texts = self.texts().join("\n      ");
            return Err(format!(
                "the note at the words has another text; what shows is\n      {texts}"
            ));
        }
        drop(icons);
        let mut icons = self.look_through()?;
        icons.retain(|mark| mark.colour.is_none());
        let wrong = self.notes_of_no_step(&text, icons)?;
        wrong
            .is_empty()
            .then_some(())
            .ok_or_else(|| wrong.join("\n    "))
    }

    /// The icons of the notes, a small square sheet with a black edge, and
    /// which shape each is.
    fn note_icons(&self) -> impl Iterator<Item = (usize, Rect)> {
        self.painted_shapes()
            .enumerate()
            .filter_map(|(nth, shape)| {
                let egui::Shape::Rect(r) = shape else {
                    return None;
                };
                let icon = r.rect.expand(1.0);
                let sized = (icon.size() - Vec2::splat(notes::ICON_SIZE))
                    .abs()
                    .max_elem()
                    < 0.1;
                (sized && r.stroke.color == Color32::BLACK && r.stroke.width > 0.0)
                    .then_some((nth, icon))
            })
    }

    /// Whether a card that belongs to `icon`, or to another at the same place,
    /// shows `note`, in text that can be read. A line goes from the icon to its card; without one, the
    /// card hangs from the icon.
    fn has_card(&self, icon: Rect, note: &str) -> bool {
        let middle = icon.center();
        let lines: Vec<egui::Pos2> = (self.painted_lines())
            .filter(|(ends, _)| ends[0].distance(middle) < 0.1)
            .map(|(ends, _)| ends[1])
            .collect();
        let mut written = self
            .painted_shapes()
            .enumerate()
            .filter_map(|(nth, shape)| {
                let egui::Shape::Text(text) = shape else {
                    return None;
                };
                let at = text_shape_rect(text);
                let start = at.left_top() + Vec2::splat(4.0);
                let shows = text_shape_color(text).to_normalized_gamma_f32()[3]
                    * self.comes_through(nth, start);
                (text.galley.text() == note && shows > 0.5).then_some(at)
            });
        written.any(|at| {
            // The smallest filled rectangle around the text.
            let around = |rect: &Rect| rect.contains(at.left_top()) && rect.width() > 100.0;
            let card = (self.painted_rects())
                .filter(|r| r.fill.a() == 255 && r.blur_width == 0.0)
                .map(|r| r.rect)
                .filter(around)
                .min_by(|a, b| a.area().total_cmp(&b.area()));
            card.is_some_and(|card| match lines[..] {
                [] => card.expand(2.0 * notes::ICON_SIZE).intersects(icon),
                _ => lines.iter().any(|to| card.expand(3.0).contains(*to)),
            })
        })
    }

    /// Presses the keys for Quit, and waits for nothing but the frames in
    /// which the window closes or asks.
    pub(super) fn quit(&mut self) -> Outcome {
        self.open_app()?;
        self.press(egui::Key::Q, Modifiers::COMMAND);
        self.go_on_closing();
        Ok(())
    }

    /// Presses the button that closes the window. On macOS that is the
    /// system's own.
    pub(super) fn close(&mut self) -> Outcome {
        let button = self.open_app()?.bar.close;
        if cfg!(target_os = "macos") {
            self.closing = true;
        } else if button.is_positive() {
            self.past_double_click();
            self.click(button.center());
        } else {
            return Err("no button closes the window".to_owned());
        }
        self.go_on_closing();
        Ok(())
    }

    /// Runs the frame that is told of a Close, if one was sent.
    fn go_on_closing(&mut self) {
        while self.closing && !self.has_closed() {
            self.frames(1, vec![]);
        }
    }

    pub(super) fn expect_question(&mut self, heading: &str) -> Outcome {
        self.wait(&format!("the question: {heading}"), |w, _| {
            w.text_rect(heading).is_some()
        })
        .map_err(|why| format!("{why}\n    what shows is {:?}", self.texts()))
    }

    /// Clicks the button `answer` of the question.
    pub(super) fn answer(&mut self, answer: &str) -> Outcome {
        if !self.open_app()?.is_asking() {
            return Err("nothing is asked".to_owned());
        }
        self.click_when_there(&format!("the button: {answer}"), |w| w.text_rect(answer))?;
        self.go_on_closing();
        Ok(())
    }
}

fn same(a: Rect, b: Rect) -> bool {
    (a.min - b.min).abs().max_elem() < OFF && (a.max - b.max).abs().max_elem() < OFF
}

/// Whether `mark`, the icon of a note, stands at `corner`.
fn is_near(mark: &Mark, (page, corner): (usize, noido_text::Rect)) -> bool {
    mark.page == page && (mark.area.min - pos2(corner.x, corner.y)).abs().max_elem() < OFF
}

/// Adds to `seen` what of `here`, all that shows at one time, isn't there yet.
/// Two at the same place stay two.
fn add_unseen(seen: &mut Vec<Mark>, here: Vec<Mark>) {
    let mut before = seen.clone();
    for mark in here {
        let is_it = |other: &Mark| {
            other.page == mark.page && other.colour == mark.colour && same(other.area, mark.area)
        };
        match before.iter().position(is_it) {
            Some(at) => drop(before.swap_remove(at)),
            None => seen.push(mark),
        }
    }
}

/// The highlight colour that `fill` is, however opaque: that of the button
/// for it.
fn colour_of(fill: Color32) -> Option<HighlightColour> {
    let is_it = |colour: &HighlightColour| {
        let [r, g, b, _] = select::swatch_colour(*colour).to_array();
        let faded = Color32::from_rgba_unmultiplied(r, g, b, fill.a()).to_array();
        let mut both = faded.into_iter().zip(fill.to_array());
        both.all(|(a, b)| a.abs_diff(b) <= 2)
    };
    HighlightColour::ALL.into_iter().find(is_it)
}

fn on_page(area: noido_text::Rect) -> Rect {
    Rect::from_min_size(pos2(area.x, area.y), vec2(area.width, area.height))
}

fn bytes_of(file: &Path) -> Outcome<Vec<u8>> {
    std::fs::read(file).map_err(|e| format!("the document: {e}"))
}

/// A document, read by an engine that noido has no part in.
struct Text {
    bytes: PdfBytes,
    document: Box<dyn Document>,
    /// The text of each page.
    pages: Vec<PageText>,
    sizes: Vec<Size>,
}

impl Text {
    fn read(file: &Path) -> Outcome<Text> {
        let wrong = |e: EngineError| format!("the document can't be read: {e}");
        let bytes = PdfBytes::from(bytes_of(file)?);
        // As noido typesets a document it hasn't seen before.
        let presets = noido_core::Presets::default();
        let preset = presets.resolve(document::text_kind(&bytes), None);
        let engine = AnyEngine::new(file.parent().map(Path::to_owned), &preset.typography);
        let document = engine.open(bytes.clone()).map_err(wrong)?;
        let marked = document.locations().reflows();
        let mut sizes = Vec::new();
        let mut pages = Vec::new();
        for page in 0..document.page_count() {
            let size = document.page_size(page).map_err(wrong)?;
            let glyphs = document.text(page).map_err(wrong)?;
            let glyphs = noido_text::on_page(glyphs, size.width, size.height);
            pages.push(match marked {
                true => PageText::with_marked_hyphens(glyphs),
                false => PageText::new(glyphs),
            });
            sizes.push(size);
        }
        Ok(Text {
            bytes,
            document,
            pages,
            sizes,
        })
    }

    /// What `page` looks like in `size` pixels; `None` if it can't be drawn.
    fn picture(&self, page: usize, [width, height]: [usize; 2]) -> Option<Vec<Color32>> {
        let (width, height) = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
        let image = self.document.render_page(page, width, height).ok()?;
        Some(noido_render::color_image(image).pixels)
    }

    /// Where the lower left corner of the icon of a note belongs, for one at
    /// the first (0) or the last (1) `end` of `found`: over the line. Without
    /// a size.
    fn corner(&self, found: Span, end: usize) -> (usize, noido_text::Rect) {
        let areas = self.areas(found);
        let (page, area) = areas[end * (areas.len() - 1)];
        let x = area.x + end as f32 * area.width;
        let corner = noido_text::Rect {
            x,
            width: 0.0,
            height: 0.0,
            ..area
        };
        (page, corner)
    }

    /// The characters of `page` with their middle in `area`, for an error.
    fn words_under(&self, page: usize, area: Rect) -> String {
        self.chars_where(page, |place| area.contains(place.center()))
    }

    /// The characters from `at` to the end of its line, for an error.
    fn words_after(&self, page: usize, at: egui::Pos2) -> String {
        self.chars_where(page, |place| {
            place.left() > at.x - OFF && (place.top()..place.bottom()).contains(&(at.y + 1.0))
        })
    }

    fn chars_where(&self, page: usize, is: impl Fn(Rect) -> bool) -> String {
        let text = &self.pages[page];
        let here = |char: usize| {
            text.glyph_bounds(char)
                .is_some_and(|glyph| is(on_page(glyph)))
        };
        let chars = text.text().chars().enumerate();
        chars.filter(|(i, _)| here(*i)).map(|(_, c)| c).collect()
    }

    /// Where `words` are, which is to be in one place.
    fn find(&self, words: &str) -> Outcome<Span> {
        let query = Query::new(words).ok_or("no words")?;
        let passage = Joined::new(self.pages.iter().enumerate().collect()).into_passage();
        let whole: Range<noido_text::Place> = (0, 0)..(usize::MAX, 0);
        match passage.find_within(whole, &query)[..] {
            [found] => Ok(found),
            [] => Err(format!("not in the document: {words}")),
            _ => Err(format!("more than once in the document: {words}")),
        }
    }

    /// The lines of `found`, each with its page.
    fn areas(&self, found: Span) -> Vec<(usize, noido_text::Rect)> {
        let ((first, from), (last, to)) = (found.start, found.end);
        let on = |page: usize| {
            let text = &self.pages[page];
            let start = if page == first { from } else { 0 };
            let end = if page == last { to } else { text.char_count() };
            text.rects(start..end).into_iter().map(move |r| (page, r))
        };
        (first..=last).flat_map(on).collect()
    }
}
