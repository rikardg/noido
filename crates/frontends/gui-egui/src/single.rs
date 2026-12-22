//! The app of a process with one window, elsewhere than on macOS: the
//! window comes up at once, and its document loads on a worker.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use eframe::egui::{self, ViewportId};
use noido_core::Target;

use crate::app::{NoidoApp, come_forward};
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
        };
        single.load(ctx, target);
        single
    }

    /// Whether the document couldn't be opened, or was given up: for after
    /// the window has gone.
    pub fn failed(&self) -> Arc<AtomicBool> {
        self.failed.clone()
    }

    /// Loads the document on a worker, which wakes the window when done.
    fn load(&mut self, ctx: &egui::Context, target: Option<Target>) {
        let open_doc = self.open_doc.clone();
        let path = self.path.clone();
        let done = self.done.0.clone();
        let ctx = ctx.clone();
        (self.spawn)(Box::new(move || {
            // The window may have closed meanwhile.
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
            app.save_now();
            app.flush_saves();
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

    use eframe::egui::{RawInput, ViewportCommand};

    use super::*;
    use crate::app::tests::{arrival_of, blank_app};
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
            let single = &mut self.single;
            let output = self
                .ctx
                .run_ui(RawInput::default(), |ui| single.logic_pass(ui.ctx()));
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
        held.single.close();
        assert!(store.load(key).1.is_some());
        assert!(!held.has_failed());
    }
}
