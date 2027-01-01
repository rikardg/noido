//! What a document's window shows: that it is opening, the document, or
//! why it can't be opened. The window is up before the document is.

use eframe::egui::{self, ViewportCommand};
use noido_core::{Action, Keymap, Target};
use noido_state::Frame;

use crate::app::{NoidoApp, come_forward, key_presses};
use crate::instance::{self, Activation};
use crate::shell::{Request, Requests};
use crate::{failure, frame, theme, titlebar};

/// How long a window is up, in seconds, before it says that the document
/// is opening: a local file is there sooner, and shows no text that
/// flashes by.
const SAID_AFTER: f64 = 0.2;

/// What a window says while its document opens.
const OPENING: &str = "Opening…";

/// What a window shows.
pub struct Pane {
    /// The file's name, for the title bar until the document has its own.
    name: String,
    /// Where the window is asked to come forward.
    activation: Activation,
    /// Where to ask for a quit; none in a process with one window, which
    /// closes instead.
    requests: Option<Requests>,
    stage: Stage,
}

enum Stage {
    Opening {
        /// When the window first showed it, by egui's clock.
        since: Option<f64>,
        /// The window was maximized when it was last open, and isn't yet.
        maximize: bool,
        /// Where the document was asked to go since it began to open.
        target: Option<Target>,
    },
    Document(Box<NoidoApp>),
    Failed(String),
}

impl Stage {
    /// Opening, with the window to be maximized first or not.
    fn opening(maximize: bool) -> Stage {
        Stage::Opening {
            since: None,
            maximize,
            target: None,
        }
    }
}

impl Pane {
    /// A window opened with `frame` whose document, the file `name`, is
    /// still to come.
    pub fn opening(
        name: String,
        activation: Activation,
        requests: Option<Requests>,
        frame: Option<Frame>,
    ) -> Pane {
        let maximize = frame::LIVE_MAXIMIZED && frame.is_some_and(|frame| frame.maximized);
        Pane {
            name,
            activation,
            requests,
            stage: Stage::opening(maximize),
        }
    }

    /// A window that comes up with its document open.
    pub fn document(app: NoidoApp) -> Pane {
        Pane {
            name: app.name().to_owned(),
            activation: Activation::default(),
            requests: None,
            stage: Stage::Document(Box::new(app)),
        }
    }

    /// A window that comes up to say that something can't be opened, for the
    /// reason `message`: a link that names no document to wait for.
    pub fn failed(message: String, requests: Option<Requests>) -> Pane {
        Pane {
            name: "noido".to_owned(),
            activation: Activation::default(),
            requests,
            stage: Stage::Failed(message),
        }
    }

    /// Hands the window to the document: the reader has the window as they
    /// want it, so it neither moves nor comes forward.
    pub fn fill(&mut self, mut app: NoidoApp) {
        if let Stage::Opening {
            maximize, target, ..
        } = &mut self.stage
        {
            app.take_over(target.take(), *maximize);
        }
        let app = app.with_activation(self.activation.clone());
        self.stage = Stage::Document(Box::new(app));
    }

    /// Says why the document can't be opened.
    pub fn fail(&mut self, message: String) {
        self.stage = Stage::Failed(message);
    }

    /// The document is to be opened once more, in the same window.
    pub fn reopen(&mut self) {
        // Asked before it failed: that open is over.
        self.activation.take();
        self.stage = Stage::opening(false);
    }

    /// Where the document was asked to go while it opened.
    pub fn wanted(&mut self) -> Option<Target> {
        let asked = self.activation.take().and_then(|request| request.target);
        match &mut self.stage {
            Stage::Opening { target, .. } => asked.or(target.take()),
            Stage::Document(_) | Stage::Failed(_) => asked,
        }
    }

    /// Whether the document is still to come.
    pub fn is_opening(&self) -> bool {
        matches!(self.stage, Stage::Opening { .. })
    }

    /// Whether the document couldn't be opened.
    pub fn is_failed(&self) -> bool {
        matches!(self.stage, Stage::Failed(_))
    }

    /// Why the document couldn't be opened, if it couldn't.
    #[cfg(test)]
    pub fn failure(&self) -> Option<&str> {
        match &self.stage {
            Stage::Failed(message) => Some(message),
            Stage::Opening { .. } | Stage::Document(_) => None,
        }
    }

    /// [`app`](Self::app), for a test that only looks.
    #[cfg(test)]
    pub fn document_open(&self) -> Option<&NoidoApp> {
        match &self.stage {
            Stage::Document(app) => Some(app),
            Stage::Opening { .. } | Stage::Failed(_) => None,
        }
    }

    /// The document, once it is open.
    pub fn app(&mut self) -> Option<&mut NoidoApp> {
        match &mut self.stage {
            Stage::Document(app) => Some(app),
            Stage::Opening { .. } | Stage::Failed(_) => None,
        }
    }

    /// What a later launch asked of the window, if anything.
    pub fn take_request(&self) -> Option<instance::Request> {
        self.activation.take()
    }

    /// What runs every pass, also while the window is hidden or minimized
    /// and `show` is skipped.
    pub fn logic_pass(&mut self, ctx: &egui::Context) {
        match &mut self.stage {
            Stage::Document(app) => app.logic_pass(ctx),
            Stage::Opening { target, .. } => {
                let Some(request) = self.activation.take() else {
                    return;
                };
                come_forward(ctx);
                // Kept for the document: the last one asked for wins.
                *target = request.target.or(target.take());
            }
            Stage::Failed(_) => {}
        }
    }

    /// One frame of the window.
    pub fn show(&mut self, ui: &mut egui::Ui, parent: Option<&eframe::Frame>) {
        if let Stage::Document(app) = &mut self.stage {
            app.show(ui, parent);
            return;
        }
        let ctx = ui.ctx().clone();
        self.handle_keys(&ctx);
        if !cfg!(target_os = "macos") {
            frame::resize_edges(&ctx);
        }
        titlebar::panel(ui, |ui| titlebar::show_plain(ui, &self.name));
        match &mut self.stage {
            Stage::Opening {
                since, maximize, ..
            } => {
                if std::mem::take(maximize) {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
                }
                let now = ctx.input(|i| i.time);
                let left = *since.get_or_insert(now) + SAID_AFTER - now;
                if left > 0.0 {
                    ctx.request_repaint_after_secs(left as f32);
                }
                opening(ui, left <= 0.0);
            }
            Stage::Failed(message) => {
                let close = egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| failure::show(ui, message))
                    .inner;
                if close {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
            Stage::Document(_) => {}
        }
        if !cfg!(target_os = "macos") {
            frame::border(&ctx);
        }
    }

    /// Quit and Close window work as in a document's window.
    fn handle_keys(&self, ctx: &egui::Context) {
        let keymap = Keymap::native();
        for (press, _) in key_presses(ctx) {
            match (keymap.action(press, false), &self.requests) {
                (Some(Action::Quit), Some(requests)) => requests.send(Request::Quit),
                (Some(Action::Quit | Action::CloseWindow), _) => {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                _ => {}
            }
        }
    }
}

/// The page area of a window whose document is opening, which it says in
/// the middle once it is `said`.
fn opening(ui: &mut egui::Ui, said: bool) {
    let theme = theme::Theme::current(ui.ctx());
    let mode = ui.ctx().theme();
    let frame = theme.frame(mode, theme::Surface::Central, ui.style());
    egui::CentralPanel::default().frame(frame).show(ui, |ui| {
        if said {
            ui.centered_and_justified(|ui| {
                ui.add(egui::Label::new(egui::RichText::new(OPENING).weak()).selectable(false))
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};

    use super::*;
    use crate::app::tests::{arrival_of, blank_app};

    const SIZE: egui::Vec2 = vec2(900.0, 700.0);

    /// A pane in a window of its own.
    struct Screen {
        ctx: egui::Context,
        pane: Pane,
        activation: Activation,
        time: f64,
        commands: Vec<ViewportCommand>,
        repaint: Duration,
        shapes: Vec<egui::epaint::ClippedShape>,
    }

    impl Screen {
        fn new() -> Self {
            Self::with(None, None)
        }

        fn with(requests: Option<Requests>, frame: Option<Frame>) -> Self {
            let ctx = egui::Context::default();
            crate::theme::install_preset(&ctx, "adwaita");
            // egui's own shortcut closes the window; noido turns it off.
            ctx.options_mut(|o| o.quit_shortcuts.clear());
            let activation = Activation::default();
            let name = "network analysis.pdf".to_owned();
            Self {
                ctx,
                pane: Pane::opening(name, activation.clone(), requests, frame),
                activation,
                time: 0.0,
                commands: Vec::new(),
                repaint: Duration::MAX,
                shapes: Vec::new(),
            }
        }

        fn failed() -> Self {
            let mut screen = Self::new();
            screen.pane.fail("/books/x.pdf: no such file".to_owned());
            screen.at(0.0);
            screen
        }

        /// One frame at `time` with `events`.
        fn frame(&mut self, time: f64, events: Vec<Event>) {
            self.time = time;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
                time: Some(time),
                events,
                ..Default::default()
            };
            let pane = &mut self.pane;
            let output = self.ctx.run_ui(input, |ui| {
                pane.logic_pass(ui.ctx());
                pane.show(ui, None);
            });
            self.shapes = output.shapes.clone();
            if let Some(viewport) = output.viewport_output.get(&egui::ViewportId::ROOT) {
                self.commands.extend(viewport.commands.iter().cloned());
                self.repaint = viewport.repaint_delay;
            }
            output.drop_without_applying_deltas();
        }

        fn at(&mut self, time: f64) {
            self.frame(time, vec![]);
        }

        fn next(&mut self, events: Vec<Event>) {
            self.frame(self.time + 0.001, events);
        }

        fn press(&mut self, key: Key, modifiers: Modifiers) {
            self.next(vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }]);
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.next(vec![Event::PointerMoved(from)]);
            self.next(vec![button(from, true)]);
            self.next(vec![Event::PointerMoved(to)]);
            self.next(vec![button(to, false)]);
        }

        fn says(&self, text: &str) -> bool {
            fn said(shape: &egui::Shape, text: &str) -> bool {
                match shape {
                    egui::Shape::Text(t) => t.galley.text() == text,
                    egui::Shape::Vec(shapes) => shapes.iter().any(|s| said(s, text)),
                    _ => false,
                }
            }
            self.shapes.iter().any(|c| said(&c.shape, text))
        }

        fn sent(&self, command: ViewportCommand) -> bool {
            self.commands.contains(&command)
        }
    }

    fn requests() -> (Requests, mpsc::Receiver<Request>) {
        let (tx, rx) = mpsc::channel();
        (Requests::new(tx, Arc::new(|| {})), rx)
    }

    #[test]
    fn opening_is_said_after_200_ms() {
        let mut screen = Screen::new();
        screen.at(5.0);
        assert!(!screen.says("Opening…"));
        assert!(
            screen.repaint <= Duration::from_millis(200),
            "sleeps past it: {:?}",
            screen.repaint
        );
        screen.at(5.19);
        assert!(!screen.says("Opening…"));
        screen.at(5.21);
        assert!(screen.says("Opening…"));
    }

    #[test]
    fn the_name_is_in_the_bar_until_the_document_is() {
        let mut screen = Screen::new();
        screen.at(0.0);
        assert!(screen.says("network analysis.pdf"));
        let screen = Screen::failed();
        assert!(screen.says("network analysis.pdf"));
    }

    #[test]
    fn the_bar_moves_the_window() {
        for mut screen in [Screen::new(), Screen::failed()] {
            screen.at(0.0);
            screen.drag(pos2(450.0, 20.0), pos2(500.0, 60.0));
            assert!(screen.sent(ViewportCommand::StartDrag));
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_edges_resize_the_window() {
        for mut screen in [Screen::new(), Screen::failed()] {
            screen.at(0.0);
            screen.drag(pos2(1.0, 400.0), pos2(1.0, 400.0));
            assert!(screen.sent(ViewportCommand::BeginResize(egui::ResizeDirection::West)));
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_close_button_closes() {
        for mut screen in [Screen::new(), Screen::failed()] {
            screen.at(0.0);
            // The bar's last button, its spacing in from the edge.
            let close = pos2(SIZE.x - 25.0, titlebar::TITLE_BAR_HEIGHT / 2.0);
            screen.drag(close, close);
            assert!(screen.sent(ViewportCommand::Close));
        }
    }

    #[test]
    fn close_window_closes() {
        for mut screen in [Screen::new(), Screen::failed()] {
            screen.press(Key::W, Modifiers::COMMAND);
            assert!(screen.sent(ViewportCommand::Close));
        }
    }

    #[test]
    fn quit_asks_the_shell() {
        let (requests, rx) = requests();
        let mut screen = Screen::with(Some(requests), None);
        screen.press(Key::Q, Modifiers::COMMAND);
        assert!(matches!(rx.try_recv(), Ok(Request::Quit)));
        assert!(!screen.sent(ViewportCommand::Close));
    }

    #[test]
    fn quit_with_no_shell_closes() {
        for mut screen in [Screen::new(), Screen::failed()] {
            screen.press(Key::Q, Modifiers::COMMAND);
            assert!(screen.sent(ViewportCommand::Close));
        }
    }

    #[test]
    fn escape_closes_a_failed_window_only() {
        let mut opening = Screen::new();
        opening.press(Key::Escape, Modifiers::NONE);
        assert!(!opening.sent(ViewportCommand::Close));
        let mut failed = Screen::failed();
        assert!(!failed.sent(ViewportCommand::Close));
        failed.press(Key::Escape, Modifiers::NONE);
        assert!(failed.sent(ViewportCommand::Close));
    }

    #[test]
    fn a_failure_is_drawn_with_its_reason() {
        let screen = Screen::failed();
        assert!(screen.says("Cannot open"));
        assert!(screen.says("/books/x.pdf: no such file"));
        assert!(!screen.says("Opening…"));
    }

    #[test]
    fn asked_forward_while_opening_it_comes_and_the_last_target_wins() {
        let mut screen = Screen::new();
        screen.at(0.0);
        assert!(!screen.sent(ViewportCommand::Focus));
        screen.activation.request(Some(Target::Page(1)));
        screen.at(0.1);
        assert!(screen.sent(ViewportCommand::Minimized(false)));
        assert!(screen.sent(ViewportCommand::Focus));
        screen.activation.request(Some(Target::Page(3)));
        screen.at(0.2);
        // One without a target keeps the one before.
        screen.activation.request(None);
        screen.at(0.3);
        screen
            .pane
            .fill(blank_app().opening_at(Some(Target::Page(7))));
        assert_eq!(
            arrival_of(screen.pane.app().unwrap()),
            Some(&Target::Page(3))
        );
    }

    #[test]
    fn a_document_not_asked_for_again_goes_where_it_was_going() {
        let mut screen = Screen::new();
        screen.at(0.0);
        screen
            .pane
            .fill(blank_app().opening_at(Some(Target::Page(7))));
        assert_eq!(
            arrival_of(screen.pane.app().unwrap()),
            Some(&Target::Page(7))
        );
    }

    #[test]
    fn filling_leaves_the_focus_and_the_frame_alone() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = noido_state::Store::at(dir.path());
        let frame = Frame {
            maximized: true,
            ..Frame::sized(700.0, 800.0)
        };
        let mut screen = Screen::with(None, Some(frame));
        screen.at(0.0);
        screen.commands.clear();
        let saved = noido_state::DocState {
            frame: Some(frame),
            ..crate::app::tests::remembered(0)
        };
        let key = noido_state::DocKey::new(b"x", std::path::Path::new("/x.pdf"));
        let slot = store.load(key).0;
        let app = blank_app().with_persistence(store, slot, Some(saved));
        screen.pane.fill(app);
        for _ in 0..3 {
            screen.next(vec![]);
        }
        assert!(screen.pane.app().is_some());
        let moved = |c: &ViewportCommand| {
            matches!(
                c,
                ViewportCommand::Focus
                    | ViewportCommand::Maximized(_)
                    | ViewportCommand::InnerSize(_)
                    | ViewportCommand::OuterPosition(_)
            )
        };
        assert!(!screen.commands.iter().any(moved), "{:?}", screen.commands);
    }

    #[test]
    fn a_target_asked_for_before_a_failure_is_not_kept() {
        let mut screen = Screen::new();
        screen.at(0.0);
        screen.activation.request(Some(Target::Page(5)));
        // It fails before the window has had a pass to see that.
        screen.pane.fail("/books/x.pdf: no such file".to_owned());
        screen.pane.reopen();
        screen.at(0.1);
        screen
            .pane
            .fill(blank_app().opening_at(Some(Target::Page(2))));
        assert_eq!(
            arrival_of(screen.pane.app().unwrap()),
            Some(&Target::Page(2))
        );
    }

    /// A local file's document is there before the window's first frame.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_document_there_before_the_first_frame_is_still_maximized() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = noido_state::Store::at(dir.path());
        let frame = Frame {
            maximized: true,
            ..Frame::sized(700.0, 800.0)
        };
        let saved = noido_state::DocState {
            frame: Some(frame),
            ..crate::app::tests::remembered(0)
        };
        let key = noido_state::DocKey::new(b"x", std::path::Path::new("/x.pdf"));
        let slot = store.load(key).0;
        let mut screen = Screen::with(None, Some(frame));
        screen
            .pane
            .fill(blank_app().with_persistence(store, slot, Some(saved)));
        screen.at(0.0);
        assert!(screen.sent(ViewportCommand::Maximized(true)));
        let app = screen.pane.app().unwrap();
        assert!(app.window_frame().unwrap().maximized);
    }

    /// Where the maximized state is reported live: not on macOS.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_maximized_window_is_maximized_once_while_opening() {
        let frame = Frame {
            maximized: true,
            ..Frame::sized(700.0, 800.0)
        };
        let mut screen = Screen::with(None, Some(frame));
        screen.at(0.0);
        assert!(screen.sent(ViewportCommand::Maximized(true)));
        screen.commands.clear();
        screen.at(0.1);
        assert!(!screen.sent(ViewportCommand::Maximized(true)));
    }
}
