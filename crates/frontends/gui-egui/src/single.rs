//! The app of a process with one window, elsewhere than on macOS: the
//! window comes up at once, and its document loads on a worker.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use eframe::egui::{self, ViewportCommand, ViewportId};
use noido_core::Target;

use crate::app::{NoidoApp, come_forward};
use crate::feed::Feeds;
use crate::leave::{Leaving, Question};
use crate::pane::Pane;
use crate::shell::{GIVEN_UP, OpenDoc, Spawn, load_guarded};
use crate::windows::Windows;

/// What the opened document's app gets before it takes the window.
pub type Finish = Box<dyn FnOnce(NoidoApp) -> NoidoApp>;

/// How a load ended.
type Done = Result<NoidoApp, String>;

/// One window, and the document it is for.
pub struct Single {
    path: PathBuf,
    pane: Pane,
    open_doc: OpenDoc,
    spawn: Spawn,
    /// Until the document is open.
    finish: Option<Finish>,
    /// Where a load's result comes in; one runs at a time.
    done: (mpsc::Sender<Done>, mpsc::Receiver<Done>),
    /// See [`Single::failed`].
    failed: Arc<AtomicBool>,
    /// Whether a signal ends the process: the window closes without asking
    /// about changes that can't be saved.
    ending: Arc<AtomicBool>,
    /// Whether it closes with changes not saved: the reader was asked, or
    /// has nothing to lose.
    anyway: Arc<AtomicBool>,
    retry_wait: std::time::Duration,
    /// Where the settings and presets are saved.
    feeds: Feeds,
}

impl Single {
    /// Starts loading `path`, to go to `target`, for the window `pane` is
    /// in, the root of `ctx`.
    pub fn open(
        ctx: &egui::Context,
        path: PathBuf,
        target: Option<Target>,
        pane: Pane,
        open_doc: OpenDoc,
        spawn: Spawn,
        finish: Finish,
    ) -> Single {
        let mut single = Single {
            path,
            pane,
            open_doc,
            spawn,
            finish: Some(finish),
            done: mpsc::channel(),
            failed: Arc::default(),
            ending: Arc::default(),
            anyway: Arc::default(),
            retry_wait: crate::app::RETRY_WAIT,
            feeds: Feeds::default(),
        };
        single.load(ctx, target);
        single
    }

    /// Closes without a question once `ending` is set.
    pub fn with_ending(mut self, ending: Arc<AtomicBool>) -> Self {
        self.ending = ending;
        self
    }

    /// Has the end of the process wait for what `feeds` are writing.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn with_feeds(mut self, feeds: Feeds) -> Self {
        self.feeds = feeds;
        self
    }

    /// Whether the document couldn't be opened, or was given up: for after
    /// the window has gone.
    pub fn failed(&self) -> Arc<AtomicBool> {
        self.failed.clone()
    }

    /// The window's document, once it is open; why it can't be, if it can't.
    #[cfg(test)]
    pub(crate) fn document(&self) -> Result<Option<&NoidoApp>, &str> {
        self.pane
            .failure()
            .map_or(Ok(self.pane.document_open()), Err)
    }

    /// Loads the document on a worker, which wakes the window when done.
    fn load(&mut self, ctx: &egui::Context, target: Option<Target>) {
        let open_doc = self.open_doc.clone();
        let path = self.path.clone();
        let done = self.done.0.clone();
        let ctx = ctx.clone();
        (self.spawn)(Box::new(move || {
            // The window may have closed meanwhile.
            #[allow(clippy::disallowed_methods, reason = "on a worker")]
            let _ = done.send(load_guarded(
                &open_doc,
                &path,
                &Windows::<()>::canonical(&path),
                target,
                ViewportId::ROOT,
            ));
            ctx.request_repaint_of(ViewportId::ROOT);
        }));
    }

    /// What runs every pass, also while the window is minimized.
    fn logic_pass(&mut self, ctx: &egui::Context) {
        match self.done.1.try_recv() {
            Ok(Ok(app)) => {
                let app = match self.finish.take() {
                    Some(finish) => finish(app),
                    None => app,
                };
                self.pane.fill(app);
                self.failed.store(false, Ordering::SeqCst);
            }
            Ok(Err(message)) => self.fail(message),
            Err(_) => {}
        }
        // A later launch of a file that failed tries it again, here.
        if self.pane.is_failed()
            && let Some(request) = self.pane.take_request()
        {
            come_forward(ctx);
            self.pane.reopen();
            self.load(ctx, request.target);
        }
        self.pane.logic_pass(ctx);
        if ctx.input(|i| i.viewport().close_requested())
            && !self.ending.load(Ordering::SeqCst)
            && !self.anyway.load(Ordering::SeqCst)
        {
            self.save_or_stay(ctx);
        }
    }

    /// Saves the document of the window, which is about to close. If that
    /// can't be done, and the reader's work would be lost, the window stays,
    /// and asks.
    fn save_or_stay(&mut self, ctx: &egui::Context) {
        let Some(app) = self.pane.app() else {
            return;
        };
        let Some(unsaved) = app.save_or_why(None) else {
            return;
        };
        if !unsaved.lost {
            // Said on stderr once the window has closed. Tried twice by
            // now, it isn't waited for as long as a first save is.
            self.anyway.store(true, Ordering::SeqCst);
            return;
        }
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        let (anyway, window) = (self.anyway.clone(), ctx.clone());
        app.ask(Question::new(Leaving::App, vec![unsaved], move || {
            anyway.store(true, Ordering::SeqCst);
            window.send_viewport_cmd(ViewportCommand::Close);
        }));
        come_forward(ctx);
        ctx.request_repaint();
    }

    /// Says why the document isn't open, on stderr as well: at once, not
    /// when the window has closed.
    fn fail(&mut self, message: String) {
        eprintln!("noido: {message}");
        self.failed.store(true, Ordering::SeqCst);
        self.pane.fail(message);
    }

    /// The window has closed: saves the document, or gives the open up.
    fn close(&mut self) {
        if self.pane.is_opening() {
            self.fail(format!("{}: {GIVEN_UP}", self.path.display()));
        } else if let Some(app) = self.pane.app() {
            // Too late to ask. The first save of a quit is waited for as
            // long as it takes; one that has failed before is not.
            let unsaved = if self.anyway.load(Ordering::SeqCst) {
                app.save_again(self.retry_wait)
            } else {
                app.save_or_why(None)
            };
            if let Some(unsaved) = unsaved {
                eprintln!("noido: {unsaved}");
                app.give_up_saving();
            }
        }
        // The document's save has handed over what was still being typed.
        let unsaved = self.feeds.save_by(Instant::now() + self.retry_wait);
        for unsaved in &unsaved {
            eprintln!("noido: {unsaved}");
        }
        if !unsaved.is_empty() {
            self.feeds.give_up();
        }
    }
}

impl eframe::App for Single {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.logic_pass(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.pane.show(ui, Some(&*frame));
    }

    fn on_exit(&mut self) {
        self.close();
    }

    /// egui's own memory isn't wanted.
    fn persist_egui_memory(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;

    use eframe::egui::RawInput;

    use super::*;
    use crate::app::tests::{arrival_of, blank_app, pin_first_page, unpin_first_page};
    use crate::instance::Activation;
    use crate::shell::Job;

    /// A window whose loads wait until the test runs them.
    struct Held {
        ctx: egui::Context,
        single: Single,
        activation: Activation,
        jobs: Arc<Mutex<Vec<Job>>>,
        /// How often `finish` ran.
        finished: Arc<AtomicUsize>,
    }

    impl Held {
        fn new(open_doc: OpenDoc) -> Held {
            let ctx = egui::Context::default();
            let _ = ctx.run_logic(&RawInput::default(), |_| {});
            let activation = Activation::default();
            let jobs: Arc<Mutex<Vec<Job>>> = Arc::default();
            let finished: Arc<AtomicUsize> = Arc::default();
            let (held, count) = (jobs.clone(), finished.clone());
            let single = Single::open(
                &ctx,
                PathBuf::from("/books/x.pdf"),
                Some(Target::Page(7)),
                Pane::opening("x.pdf".to_owned(), activation.clone(), None, None),
                open_doc,
                Box::new(move |job| held.lock().unwrap().push(job)),
                Box::new(move |app| {
                    count.fetch_add(1, Ordering::SeqCst);
                    app.with_name("finished".to_owned())
                }),
            );
            Held {
                ctx,
                single,
                activation,
                jobs,
                finished,
            }
        }

        /// Runs the one load waiting, as its worker would.
        fn work(&self) {
            let mut jobs = std::mem::take(&mut *self.jobs.lock().unwrap());
            assert_eq!(jobs.len(), 1, "one load at a time");
            jobs.remove(0)();
        }

        /// One pass of the window; the commands it sent.
        fn pass(&mut self) -> Vec<ViewportCommand> {
            self.pass_with(RawInput::default())
        }

        /// A pass in which the window is asked to close, by its button or
        /// the desktop; the commands it sent.
        fn close_requested(&mut self) -> Vec<ViewportCommand> {
            let info = egui::ViewportInfo {
                events: vec![egui::ViewportEvent::Close],
                ..Default::default()
            };
            self.pass_with(RawInput {
                viewports: std::iter::once((ViewportId::ROOT, info)).collect(),
                ..Default::default()
            })
        }

        /// A window with a page pinned whose saves all fail: a file is
        /// where the store's `docs` directory belongs, the path given.
        fn unsaveable(dir: &tempfile::TempDir) -> (Held, std::path::PathBuf) {
            let blocked = dir.path().join("docs");
            std::fs::write(&blocked, "not a directory").unwrap();
            let store = noido_state::Store::at(dir.path());
            let mut held = Held::new(Arc::new(move |path, _, _, _| {
                let (slot, restored) = store.load(noido_state::DocKey::new(b"x", path));
                Ok(blank_app().with_persistence(store.clone(), slot, restored))
            }));
            held.work();
            held.pass();
            pin_first_page(held.single.pane.app().unwrap());
            (held, blocked)
        }

        fn asks(&mut self) -> bool {
            self.single.pane.app().unwrap().is_asking()
        }

        fn pass_with(&mut self, input: RawInput) -> Vec<ViewportCommand> {
            let single = &mut self.single;
            let output = self.ctx.run_ui(input, |ui| single.logic_pass(ui.ctx()));
            let commands = output.viewport_output[&ViewportId::ROOT].commands.clone();
            output.drop_without_applying_deltas();
            commands
        }

        fn has_failed(&self) -> bool {
            self.single.failed().load(Ordering::SeqCst)
        }
    }

    /// Opens blank documents; fails, or panics, while `broken` says so.
    fn opens(broken: Arc<Mutex<Option<&'static str>>>) -> OpenDoc {
        Arc::new(move |path, _, target, _| {
            let broken = *broken.lock().unwrap();
            match broken {
                Some("panic") => panic!("a broken file"),
                Some(why) => Err(format!("{}: {why}", path.display())),
                None => Ok(blank_app().opening_at(target)),
            }
        })
    }

    #[cfg(unix)]
    #[test]
    fn a_load_is_given_the_path_as_given_and_the_real_one() {
        let dir = tempfile::TempDir::new().unwrap();
        let (real, link) = (dir.path().join("real.pdf"), dir.path().join("link.pdf"));
        std::fs::write(&real, b"x").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let given = Arc::new(Mutex::new(Vec::new()));
        let into = given.clone();
        let mut held = Held::new(Arc::new(move |path, real, _, _| {
            into.lock()
                .unwrap()
                .push((path.to_owned(), real.to_owned()));
            Err("not now".to_owned())
        }));
        held.work();
        held.single.path = link.clone();
        let ctx = held.ctx.clone();
        held.single.load(&ctx, None);
        held.work();
        let real = std::fs::canonicalize(real).unwrap();
        assert_eq!(given.lock().unwrap().last(), Some(&(link, real)));
    }

    #[test]
    fn the_window_is_opening_until_its_document_is_in() {
        let mut held = Held::new(opens(Arc::default()));
        held.pass();
        assert!(held.single.pane.is_opening());
        for _ in 0..3 {
            held.pass();
        }
        assert!(!held.ctx.has_requested_repaint());
        held.work();
        assert!(held.ctx.has_requested_repaint(), "not woken");
        held.pass();
        let app = held.single.pane.app().expect("the document is in");
        assert_eq!(app.name(), "finished");
        assert_eq!(arrival_of(app), Some(&Target::Page(7)));
        assert_eq!(held.finished.load(Ordering::SeqCst), 1);
        assert!(!held.has_failed());
    }

    #[test]
    fn a_failed_load_is_shown_and_a_later_launch_tries_again() {
        let broken = Arc::new(Mutex::new(Some("no such file")));
        let mut held = Held::new(opens(broken.clone()));
        held.work();
        held.pass();
        assert!(held.single.pane.is_failed());
        assert!(held.has_failed());
        assert_eq!(held.finished.load(Ordering::SeqCst), 0);

        *broken.lock().unwrap() = None;
        held.activation.request(Some(Target::Page(1)));
        let commands = held.pass();
        assert!(commands.contains(&ViewportCommand::Focus), "{commands:?}");
        assert!(held.single.pane.is_opening());
        held.work();
        held.pass();
        let app = held.single.pane.app().expect("the document is in");
        assert_eq!(arrival_of(app), Some(&Target::Page(1)));
        assert!(!held.has_failed());
    }

    #[test]
    fn a_load_that_panics_is_a_failure() {
        let mut held = Held::new(opens(Arc::new(Mutex::new(Some("panic")))));
        held.work();
        held.pass();
        assert!(held.single.pane.is_failed());
        assert!(held.has_failed());
    }

    #[test]
    fn closing_while_opening_is_a_failure() {
        let mut held = Held::new(opens(Arc::default()));
        held.pass();
        assert!(!held.has_failed());
        held.single.close();
        assert!(held.has_failed());
    }

    #[test]
    fn a_close_that_cannot_save_asks_instead() {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut held, _) = Held::unsaveable(&dir);
        assert!(!held.asks());
        let commands = held.close_requested();
        assert!(
            commands.contains(&ViewportCommand::CancelClose),
            "{commands:?}"
        );
        assert!(commands.contains(&ViewportCommand::Focus), "{commands:?}");
        assert!(held.asks());
        // Not again by itself.
        assert!(!held.pass().contains(&ViewportCommand::CancelClose));
        // Going ahead closes, and is not asked about.
        crate::app::tests::go_anyway(held.single.pane.app().unwrap());
        assert!(held.pass().contains(&ViewportCommand::Close));
        assert!(
            !held
                .close_requested()
                .contains(&ViewportCommand::CancelClose)
        );
        assert!(!held.asks());
        held.single.close();
    }

    #[test]
    fn a_close_that_loses_only_the_place_does_not_ask() {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut held, _) = Held::unsaveable(&dir);
        unpin_first_page(held.single.pane.app().unwrap());
        let commands = held.close_requested();
        assert!(
            !commands.contains(&ViewportCommand::CancelClose),
            "{commands:?}"
        );
        assert!(!held.asks());
        // It has been waited for: on the way out only as after a question.
        assert!(held.single.anyway.load(Ordering::SeqCst));
    }

    /// The first saves failed; the last try, for which a pipe is where the
    /// document's file belongs, never ends.
    #[cfg(unix)]
    #[test]
    fn a_save_that_hangs_does_not_hold_up_quitting_anyway() {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut held, blocked) = Held::unsaveable(&dir);
        held.close_requested();
        std::fs::remove_file(&blocked).unwrap();
        let store = noido_state::Store::at(dir.path());
        let key = noido_state::DocKey::new(b"x", std::path::Path::new("/books/x.pdf"));
        let pipe = store.state_path(&store.load(key).0);
        std::fs::create_dir_all(pipe.parent().unwrap()).unwrap();
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        held.single.retry_wait = std::time::Duration::ZERO;
        crate::app::tests::go_anyway(held.single.pane.app().unwrap());
        held.single.close();
        drop(held);
        crate::app::tests::let_go(&pipe);
    }

    #[test]
    fn a_close_that_saves_goes_ahead() {
        let dir = tempfile::TempDir::new().unwrap();
        let (mut held, blocked) = Held::unsaveable(&dir);
        // Asked about once; then there is room again.
        held.close_requested();
        std::fs::remove_file(&blocked).unwrap();
        assert!(
            !held
                .close_requested()
                .contains(&ViewportCommand::CancelClose)
        );
        let store = noido_state::Store::at(dir.path());
        let key = noido_state::DocKey::new(b"x", std::path::Path::new("/books/x.pdf"));
        assert!(store.load(key).1.is_some());
    }

    /// A signal may be the end of the session, which doesn't wait.
    #[test]
    fn a_close_by_a_signal_does_not_ask() {
        let dir = tempfile::TempDir::new().unwrap();
        let (held, _) = Held::unsaveable(&dir);
        let ending = Arc::new(AtomicBool::new(false));
        let mut held = Held {
            single: held.single.with_ending(ending.clone()),
            ..held
        };
        ending.store(true, Ordering::SeqCst);
        assert!(
            !held
                .close_requested()
                .contains(&ViewportCommand::CancelClose)
        );
        assert!(!held.asks());
    }

    #[test]
    fn a_window_without_its_document_closes() {
        let mut held = Held::new(opens(Arc::default()));
        assert!(
            !held
                .close_requested()
                .contains(&ViewportCommand::CancelClose)
        );
    }

    #[test]
    fn closing_waits_for_settings_and_presets() {
        let (feeds, failing) = crate::feed::tests::Failing::feeds();
        let mut held = Held::new(opens(Arc::default()));
        held.work();
        held.pass();
        held.single.feeds = feeds;
        held.single.close();
        assert_eq!(failing.asked(), ["flush", "retry", "unsaved", "give up"]);
    }

    #[test]
    fn closing_saves_the_document() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = noido_state::Store::at(dir.path());
        let key = noido_state::DocKey::new(b"x", std::path::Path::new("/books/x.pdf"));
        let (into, saved_as) = (store.clone(), key.clone());
        let mut held = Held::new(Arc::new(move |_, _, _, _| {
            let (slot, restored) = into.load(saved_as.clone());
            Ok(blank_app().with_persistence(into.clone(), slot, restored))
        }));
        held.work();
        held.pass();
        eframe::App::on_exit(&mut held.single);
        assert!(store.load(key).1.is_some());
        assert!(!held.has_failed());
    }
}
