//! The window that the tests drive the app in, and the hands that do it: the
//! keys and the pointer. What was painted is in [`painted`](super::painted).

use std::ops::DerefMut;

use super::*;

/// A window without a desktop: what it tells egui, and what came of the last
/// frame.
pub(super) struct Screen {
    pub(super) ctx: egui::Context,
    pub(super) size: Vec2,
    /// Where the window is, in points.
    pub(super) position: egui::Pos2,
    pub(super) time: f64,
    /// What the last frame painted.
    pub(super) shapes: Vec<egui::epaint::ClippedShape>,
    /// Everything the app asked of the window so far.
    pub(super) commands: Vec<egui::ViewportCommand>,
    /// The pointer's cursor after the last frame.
    pub(super) cursor: egui::CursorIcon,
    /// Where text is typed, in the field with the focus.
    pub(super) text_cursor: Option<Rect>,
    /// The URLs the app asked to open.
    pub(super) opened: Vec<String>,
    /// The text the app put on the clipboard.
    pub(super) copied: Vec<String>,
    /// Whether the window is reported as maximised.
    pub(super) maximized: bool,
    /// Whether the window is reported as full screen.
    pub(super) fullscreen: bool,
    /// Whether the next frame is told that the window is about to close.
    pub(super) closing: bool,
    /// The size of the screen the window is on, as egui reports it.
    pub(super) monitor: Option<Vec2>,
    /// When the last frame asked for the next one.
    pub(super) repaint_delay: Duration,
    /// The modifiers held; a change is sent with the next frame.
    pub(super) modifiers: Modifiers,
    /// The modifiers the app was last told of.
    sent_modifiers: Modifiers,
    /// The backend's texture limit, in pixels: egui-wgpu asks wgpu
    /// for 8192 and wgpu reports the limits the device was created
    /// with, which is what the real window sees today.
    max_texture_side: usize,
    /// Whether the window has the desktop's focus.
    pub(super) focused: bool,
    /// What a screen reader was told in the last frame, once
    /// [`Hands::nodes`] has turned that on.
    tree: Option<egui::accesskit::TreeUpdate>,
    /// The pictures that can be painted, as the graphics card would have
    /// them, without the letters. `None` unless a test wants to look at them.
    pub(super) pictures: Option<HashMap<egui::TextureId, Arc<egui::ColorImage>>>,
    /// Those the last frame was the last to paint.
    freed: Vec<egui::TextureId>,
}

impl Screen {
    /// A window of `size` with the theme `preset`.
    pub(super) fn new(preset: &str, size: Vec2, max_texture_side: usize) -> Self {
        let ctx = egui::Context::default();
        crate::theme::install_preset(&ctx, preset);
        ctx.set_theme(egui::ThemePreference::Dark);
        // As in main: quitting goes through the keymap, and the wheel
        // zooms with Mod only.
        ctx.options_mut(|o| o.quit_shortcuts.clear());
        crate::configure_wheel_zoom(&ctx);
        Self {
            ctx,
            size,
            position: pos2(0.0, 0.0),
            time: 0.0,
            shapes: vec![],
            commands: vec![],
            cursor: egui::CursorIcon::Default,
            text_cursor: None,
            opened: vec![],
            copied: vec![],
            maximized: false,
            fullscreen: false,
            closing: false,
            monitor: None,
            repaint_delay: Duration::MAX,
            modifiers: Modifiers::NONE,
            sent_modifiers: Modifiers::NONE,
            max_texture_side,
            focused: true,
            tree: None,
            pictures: None,
            freed: vec![],
        }
    }

    /// One frame with `events`, in which `app` draws the window.
    pub(super) fn frame(&mut self, mut events: Vec<Event>, app: impl FnMut(&mut egui::Ui)) {
        if self.modifiers != self.sent_modifiers {
            self.sent_modifiers = self.modifiers;
            events.insert(0, Event::ModifiersChanged(self.modifiers));
        }
        let size = if self.maximized {
            self.monitor.unwrap_or(self.size)
        } else {
            self.size
        };
        let rect = Rect::from_min_size(self.position, size);
        let closing = std::mem::take(&mut self.closing).then_some(egui::ViewportEvent::Close);
        let mut viewports = egui::ViewportIdMap::default();
        viewports.insert(
            egui::ViewportId::ROOT,
            egui::ViewportInfo {
                maximized: Some(self.maximized),
                fullscreen: Some(self.fullscreen),
                monitor_size: self.monitor,
                inner_rect: Some(rect),
                outer_rect: Some(rect),
                events: closing.into_iter().collect(),
                ..Default::default()
            },
        );
        let input = RawInput {
            viewports,
            max_texture_side: Some(self.max_texture_side),
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), self.size)),
            time: Some(self.time),
            predicted_dt: 1.0 / 60.0,
            events,
            focused: self.focused,
            ..Default::default()
        };
        self.time += 1.0 / 60.0;
        let output = self.ctx.run_ui(input, app);
        self.shapes = unpacked(&output.shapes);
        if let Some(viewport) = output.viewport_output.get(&egui::ViewportId::ROOT) {
            self.commands.extend(viewport.commands.iter().cloned());
            self.repaint_delay = viewport.repaint_delay;
            // What a window does with them, so a resize is measured
            // by the next frame.
            for command in &viewport.commands {
                match command {
                    egui::ViewportCommand::InnerSize(size) => self.size = *size,
                    egui::ViewportCommand::Maximized(maximized) => {
                        self.maximized = *maximized;
                    }
                    egui::ViewportCommand::Fullscreen(fullscreen) => {
                        self.fullscreen = *fullscreen;
                    }
                    _ => {}
                }
            }
        }
        self.cursor = output.platform_output.cursor_icon;
        self.text_cursor = output.platform_output.ime.map(|ime| ime.cursor_rect);
        for command in &output.platform_output.commands {
            match command {
                egui::OutputCommand::OpenUrl(open) => self.opened.push(open.url.clone()),
                egui::OutputCommand::CopyText(text) => self.copied.push(text.clone()),
                _ => {}
            }
        }
        self.tree = output.platform_output.accesskit_update.clone();
        if let Some(pictures) = &mut self.pictures {
            for id in std::mem::take(&mut self.freed) {
                pictures.remove(&id);
            }
            for (id, deltas) in &output.textures_delta.set {
                // Only that of the letters is ever changed in part.
                if let Some(delta) = deltas.iter().rfind(|delta| delta.is_whole()) {
                    let egui::ImageData::Color(image) = &delta.image;
                    pictures.insert(*id, image.clone());
                }
            }
            self.freed = output.textures_delta.free.iter().copied().collect();
        }
        output.drop_without_applying_deltas();
    }

    pub(super) fn started_move(&self) -> bool {
        self.commands.contains(&egui::ViewportCommand::StartDrag)
    }

    /// The theme installed in the harness.
    pub(super) fn theme(&self) -> Arc<crate::theme::Theme> {
        crate::theme::Theme::current(&self.ctx)
    }

    /// Where the widget with `id` was drawn last frame.
    pub(super) fn widget_rect(&self, id: egui::Id) -> Rect {
        self.ctx
            .read_response(id)
            .unwrap_or_else(|| panic!("{id:?} not drawn"))
            .rect
    }
}

/// Whoever uses the app in a [`Screen`], with the keys and the pointer.
pub(super) trait Hands: DerefMut<Target = Screen> + Sized {
    /// Runs `count` frames, the first of them with `events`.
    fn frames(&mut self, count: usize, events: Vec<Event>);

    /// How long `until` gives a condition: the deadline only guards a
    /// hang, and running out of it is a failure.
    const UNTIL: std::time::Duration = std::time::Duration::from_secs(30);

    /// Runs frames until `done`, for at most [`UNTIL`](Self::UNTIL). Panics
    /// when the condition never holds: a wait that gave up in silence made
    /// nine tests spend half a minute each on a predicate that could not come
    /// true, and a test that waited for what it then asserted looked
    /// exactly like one whose condition held.
    #[track_caller]
    fn until(&mut self, done: impl Fn(&Self) -> bool) {
        let held = self.comes(done);
        assert!(held, "the condition never held within {:?}", Self::UNTIL);
    }

    /// Runs frames until `done`, as [`until`](Self::until) does; whether it
    /// came to that.
    #[must_use]
    fn comes(&mut self, mut done: impl FnMut(&Self) -> bool) -> bool {
        let deadline = std::time::Instant::now() + Self::UNTIL;
        while std::time::Instant::now() < deadline {
            if done(self) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            self.frames(1, vec![]);
        }
        false
    }

    /// Presses `key` and lets go of it, in one frame, as a tap does:
    /// pressed again with no release between, egui takes it for a
    /// repeat.
    fn press(&mut self, key: egui::Key, modifiers: Modifiers) {
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        self.frames(1, vec![event(true), event(false)]);
    }

    /// Presses the primary button at `at`, moves it by `by`, releases.
    fn drag(&mut self, at: egui::Pos2, by: Vec2) {
        self.drag_with(egui::PointerButton::Primary, at, by);
    }

    /// Drags with `button` held, from `at` by `by`.
    fn drag_with(&mut self, button: egui::PointerButton, at: egui::Pos2, by: Vec2) {
        let modifiers = self.modifiers;
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        };
        self.frames(1, vec![Event::PointerMoved(at)]);
        self.frames(1, vec![button(at, true)]);
        for step in 1..=4 {
            let pos = at + by * (step as f32 / 4.0);
            self.frames(1, vec![Event::PointerMoved(pos)]);
        }
        self.frames(1, vec![button(at + by, false)]);
    }

    fn click(&mut self, at: egui::Pos2) {
        self.drag(at, Vec2::ZERO);
    }

    /// Presses and releases the primary button at `at` in one frame,
    /// as a tap on a touchpad does.
    fn tap(&mut self, at: egui::Pos2) {
        let modifiers = self.modifiers;
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        self.frames(1, vec![Event::PointerMoved(at)]);
        self.frames(1, vec![button(true), button(false)]);
    }

    /// Clicks the widget with `id`, following it while the page settles
    /// as the properties arrive, so the press lands on it.
    fn click_id(&mut self, id: egui::Id) {
        let mut rect = self.widget_rect(id);
        for _ in 0..10 {
            self.frames(1, vec![Event::PointerMoved(rect.center())]);
            let settled = self.widget_rect(id);
            if settled == rect {
                break;
            }
            rect = settled;
        }
        self.click(rect.center());
    }

    /// Clicks the middle of `text`.
    fn click_text(&mut self, text: &str) {
        let rect = self
            .text_rect(text)
            .unwrap_or_else(|| panic!("{text:?} not drawn"));
        self.click(rect.center());
    }

    /// Types `text` into the focused text field.
    fn typed(&mut self, text: &str) {
        self.frames(1, vec![Event::Text(text.into())]);
    }

    /// Presses and releases the secondary button at `at`.
    fn right_click(&mut self, at: egui::Pos2) {
        let modifiers = self.modifiers;
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers,
        };
        self.frames(1, vec![Event::PointerMoved(at)]);
        self.frames(1, vec![button(true)]);
        self.frames(1, vec![button(false)]);
        self.frames(1, vec![]);
    }

    /// The nodes a screen reader is given, in a frame of their own.
    fn nodes(&mut self) -> Vec<(NodeId, Node)> {
        self.ctx.enable_accesskit();
        self.frames(1, vec![]);
        self.tree.take().expect("no accessibility tree").nodes
    }

    /// The one node with `role` that is called `name`.
    fn node(&mut self, role: egui::Role, name: &str) -> Node {
        let nodes = self.nodes();
        let mut found = nodes
            .iter()
            .filter(|(_, n)| n.role() == role && spoken(&nodes, n) == name);
        let Some((_, node)) = found.next() else {
            let names: Vec<_> = nodes.iter().map(|(_, n)| spoken(&nodes, n)).collect();
            panic!("no {role:?} {name:?} in {names:?}");
        };
        assert!(found.next().is_none(), "more than one {role:?} {name:?}");
        node.clone()
    }

    /// Whether the toggle, or one of a set, called `name` is on.
    fn is_on(&mut self, role: egui::Role, name: &str) -> bool {
        match self.node(role, name).toggled() {
            Some(Toggled::True) => true,
            Some(Toggled::False) => false,
            other => panic!("{name:?} says neither on nor off: {other:?}"),
        }
    }
}
