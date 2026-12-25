//! Re-reads the OS theme when it changes, and installs it on the UI thread.
//!
//! The watcher's callback only says that something changed. On Linux a
//! thread of its own then reads the theme, as the desktop's services may
//! take seconds to answer. Elsewhere the UI thread does: macOS reads the
//! scroller style (overlay or always shown) only on the main thread, which
//! on macOS is the UI thread.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use eframe::egui;
use native_theme::watch::ThemeSubscription;

use super::Theme;

/// Reads the OS theme; an error keeps the current one.
type Loader = Box<dyn FnMut() -> Result<Theme, String> + Send>;

/// A running theme watcher and the changes it has signalled.
pub struct Live {
    source: Source,
    _subscription: Option<ThemeSubscription>,
}

enum Source {
    /// Changes, after which a poll reads the theme.
    Changes(Receiver<()>, Loader),
    /// Themes read on a thread.
    Themes(Receiver<Theme>),
}

/// The theme `load` gives; why there is none is said on stderr.
fn read(load: &mut Loader) -> Option<Theme> {
    load()
        .inspect_err(|error| {
            eprintln!("noido: cannot read the system theme ({error}); keeping the current one");
        })
        .ok()
}

impl Live {
    /// Starts watching the OS theme.
    pub fn start(ctx: &egui::Context) -> Self {
        // The root polls it: the only window elsewhere, the shell on macOS.
        let ctx = ctx.clone();
        let wake = move || ctx.request_repaint_of(egui::ViewportId::ROOT);
        let load = || {
            // Not where the change is signalled: a read under way then
            // would leave what it found for the next.
            native_theme::detect::invalidate_caches();
            Theme::try_from_system()
        };
        let on_a_thread = cfg!(target_os = "linux");
        let (live, tx) = if on_a_thread {
            Self::on_a_thread(load, wake.clone())
        } else {
            Self::with_loader(load)
        };
        let subscription = native_theme::watch::on_theme_change(move |_event| {
            let _ = tx.send(());
            if !on_a_thread {
                wake();
            }
        })
        .inspect_err(|error| {
            eprintln!("noido: cannot watch the system theme ({error})");
        })
        .ok();
        Self {
            _subscription: subscription,
            ..live
        }
    }

    /// A watcher that reads the theme with `load` when it is polled, and the
    /// sender that signals a change.
    pub fn with_loader(
        load: impl FnMut() -> Result<Theme, String> + Send + 'static,
    ) -> (Self, Sender<()>) {
        let (tx, changed) = mpsc::channel();
        let live = Self {
            source: Source::Changes(changed, Box::new(load)),
            _subscription: None,
        };
        (live, tx)
    }

    /// As [`with_loader`](Self::with_loader), but `load` runs on a thread of
    /// its own, which calls `wake` when there is a theme to install. It ends
    /// with the sender.
    pub fn on_a_thread(
        load: impl FnMut() -> Result<Theme, String> + Send + 'static,
        wake: impl Fn() + Send + 'static,
    ) -> (Self, Sender<()>) {
        let (tx, changed) = mpsc::channel::<()>();
        let (themes, read_ones) = mpsc::channel();
        let mut load: Loader = Box::new(load);
        let spawned = thread::Builder::new()
            .name("noido-theme".into())
            .spawn(move || {
                while changed.recv().is_ok() {
                    // Several changes are one read.
                    while changed.try_recv().is_ok() {}
                    if let Some(theme) = read(&mut load) {
                        if themes.send(theme).is_err() {
                            return;
                        }
                        wake();
                    }
                }
            });
        if let Err(error) = spawned {
            eprintln!("noido: cannot follow the system theme ({error})");
        }
        let live = Self {
            source: Source::Themes(read_ones),
            _subscription: None,
        };
        (live, tx)
    }

    /// Installs the theme if it has changed; returns whether it did. Several
    /// changes since the last poll are one.
    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        let theme = match &mut self.source {
            Source::Changes(changed, load) => {
                if changed.try_iter().count() == 0 {
                    return false;
                }
                read(load)
            }
            Source::Themes(themes) => themes.try_iter().last(),
        };
        let Some(theme) = theme else {
            return false;
        };
        theme.install(ctx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_failed_read_keeps_the_current_theme() {
        let ctx = egui::Context::default();
        let (mut live, tx) = Live::with_loader(|| Err("no portal".into()));
        tx.send(()).unwrap();
        assert!(!live.poll(&ctx));
    }

    #[test]
    fn poll_installs_a_changed_theme_once() {
        let ctx = egui::Context::default();
        let (mut live, tx) = Live::with_loader(|| Ok(Theme::preset("adwaita").unwrap()));
        assert!(!live.poll(&ctx));
        tx.send(()).unwrap();
        assert!(live.poll(&ctx));
        assert!(!live.poll(&ctx));
        assert_eq!(
            Theme::current(&ctx).palette(egui::Theme::Dark).panel,
            egui::Color32::from_rgb(0x22, 0x22, 0x26)
        );
    }

    #[test]
    fn a_changed_accent_reaches_the_selection_in_both_modes() {
        let ctx = egui::Context::default();
        let preset = || Theme::preset("macos-tahoe").unwrap();
        preset().install(&ctx);
        let (mut live, tx) = Live::with_loader(move || {
            Ok(preset().with_accent(
                native_theme::Rgba::rgb(0xe1, 0xac, 0x15),
                native_theme::Rgba::rgb(0xd1, 0x9e, 0x00),
            ))
        });
        tx.send(()).unwrap();
        assert!(live.poll(&ctx));
        for (mode, fill) in [
            (
                egui::Theme::Light,
                egui::Color32::from_rgb(0xe1, 0xac, 0x15),
            ),
            (egui::Theme::Dark, egui::Color32::from_rgb(0xd1, 0x9e, 0x00)),
        ] {
            let selection = ctx.style_of(mode).visuals.selection;
            assert_eq!(selection.bg_fill, fill, "{mode:?}");
            assert_eq!(selection.stroke.color, egui::Color32::BLACK, "{mode:?}");
        }
    }

    /// On Linux the desktop's services answer in their own time.
    #[test]
    fn a_theme_read_on_a_thread_holds_up_no_poll() {
        let ctx = egui::Context::default();
        let guard = std::time::Duration::from_secs(30);
        let (started, starts) = mpsc::channel();
        let (answer, answers) = mpsc::channel::<&str>();
        let (woken, wakes) = mpsc::channel();
        let (mut live, tx) = Live::on_a_thread(
            move || {
                started.send(std::thread::current().id()).unwrap();
                let name = answers.recv_timeout(guard).map_err(|e| e.to_string())?;
                Theme::preset(name).ok_or_else(|| name.to_owned())
            },
            move || woken.send(()).unwrap(),
        );
        assert!(!live.poll(&ctx));
        tx.send(()).unwrap();
        assert!(!live.poll(&ctx));
        assert_ne!(
            starts.recv_timeout(guard).unwrap(),
            std::thread::current().id()
        );
        // Two more changes while the first is read: one read after it.
        tx.send(()).unwrap();
        tx.send(()).unwrap();
        assert!(!live.poll(&ctx), "nothing is read yet");
        answer.send("adwaita").unwrap();
        wakes.recv_timeout(guard).unwrap();
        assert!(live.poll(&ctx));
        assert!(!live.poll(&ctx), "installed twice");
        let panel = |ctx: &egui::Context| Theme::current(ctx).palette(egui::Theme::Dark).panel;
        let adwaita = panel(&ctx);
        starts.recv_timeout(guard).unwrap();
        answer.send("no such theme").unwrap();
        tx.send(()).unwrap();
        starts.recv_timeout(guard).unwrap();
        // That one failed, and changed nothing.
        assert!(!live.poll(&ctx));
        assert_eq!(panel(&ctx), adwaita);
        // It ends with what signals the changes.
        drop(tx);
        answer.send("macos-tahoe").unwrap();
        wakes.recv_timeout(guard).unwrap();
        assert!(live.poll(&ctx));
        assert_ne!(panel(&ctx), adwaita);
        assert!(starts.recv_timeout(guard).is_err(), "read once more");
    }

    /// The watcher's callback runs off the main thread, where macOS can't
    /// tell the scroller style; the UI thread reads the theme, once for a
    /// burst of changes.
    #[test]
    fn the_theme_is_read_on_the_polling_thread_once_per_burst() {
        let ctx = egui::Context::default();
        let reads = Arc::new(Mutex::new(Vec::new()));
        let log = reads.clone();
        let (mut live, tx) = Live::with_loader(move || {
            log.lock().unwrap().push(std::thread::current().id());
            Ok(Theme::preset("adwaita").unwrap())
        });
        std::thread::spawn(move || {
            for _ in 0..3 {
                tx.send(()).unwrap();
            }
        })
        .join()
        .unwrap();
        assert!(live.poll(&ctx));
        assert_eq!(*reads.lock().unwrap(), vec![std::thread::current().id()]);
    }
}
