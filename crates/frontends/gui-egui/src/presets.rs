//! The typeset presets as every window of the process has them.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Instant;

use noido_core::Presets;
use noido_settings::{Change, LoadError, PresetsFile, SaveError};
use notify::{RecursiveMode, Watcher};

use crate::feed::{Feed, Kept};
use crate::watch::{Debounce, QUIET, concerns};

/// The presets, and the file they are kept in.
pub type PresetsFeed = Feed<PresetsFile>;

impl Kept for PresetsFile {
    type Value = Presets;
    type Change = Change;

    const NAME: &'static str = "the presets";

    #[allow(clippy::disallowed_methods, reason = "on the thread of the feed")]
    fn load(&self) -> Result<Presets, LoadError> {
        self.load()
    }

    #[allow(clippy::disallowed_methods, reason = "on the thread of the feed")]
    fn save(&self, change: &Change, _all: &Presets) -> Result<Presets, SaveError> {
        self.save(change)
    }

    #[allow(clippy::disallowed_methods, reason = "on the thread of the feed")]
    fn replace(&self, presets: &Presets) -> io::Result<()> {
        self.replace(presets)
    }

    fn apply(change: &Change, presets: &mut Presets) {
        change.apply(presets);
    }

    fn path(&self) -> &Path {
        self.path()
    }

    fn trouble(&self, error: &LoadError) -> Option<String> {
        Some(format!("{}: {error}", self.path().display()))
    }
}

impl PresetsFeed {
    /// Takes up what another noido saves, from now on. Where the file can't
    /// be watched, it is still read before each change.
    #[allow(clippy::disallowed_methods, reason = "at launch, before the window")]
    pub fn watch(self: &Arc<Self>) {
        let Some(file) = self.file() else { return };
        // Where the file is, and where it is written if it is a link.
        let real = std::fs::canonicalize(file.path());
        let mut paths = vec![file.path().to_owned()];
        paths.extend(real.ok());
        let (events_tx, events) = mpsc::channel();
        let Ok(mut watcher) = notify::recommended_watcher(events_tx) else {
            return;
        };
        for dir in paths.iter().filter_map(|path| path.parent()) {
            // Made for a first noido, so that what a second saves is seen.
            let watched = std::fs::create_dir_all(dir)
                .map_err(notify::Error::io)
                .and_then(|()| watcher.watch(dir, RecursiveMode::NonRecursive));
            if let Err(e) = watched {
                eprintln!("noido: cannot watch {}: {e}", dir.display());
            }
        }
        let names: Vec<_> = paths
            .iter()
            .filter_map(|path| path.file_name().map(ToOwned::to_owned))
            .collect();
        let feed = Arc::downgrade(self);
        let spawned = thread::Builder::new()
            .name("noido-presets".into())
            .spawn(move || {
                let mut debounce = Debounce::new(QUIET);
                // What was saved between the first read and the watch.
                debounce.event(Instant::now());
                loop {
                    let event = match debounce.wait(Instant::now()) {
                        Some(quiet) => events.recv_timeout(quiet),
                        None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
                    };
                    match event {
                        Ok(Ok(event)) if names.iter().any(|name| concerns(&event, name)) => {
                            debounce.event(Instant::now());
                        }
                        // The feed is gone, and its watcher with it.
                        Err(RecvTimeoutError::Disconnected) => return,
                        _ => {}
                    }
                    if debounce.fire(Instant::now()) {
                        let Some(feed) = feed.upgrade() else { return };
                        feed.refresh();
                    }
                }
            });
        if spawned.is_ok() {
            *self.watcher.lock().unwrap_or_else(|e| e.into_inner()) = Some(watcher);
        }
    }
}

#[cfg(test)]
mod tests {
    use noido_core::{Preset, PresetId, TextKind, Typography};

    use super::*;
    use crate::watch::Waker;

    fn mine(size: f64) -> Preset {
        Preset {
            id: PresetId("x".into()),
            name: "Mine".into(),
            typography: Typography {
                size,
                ..Typography::a4()
            },
        }
    }

    fn feed(dir: &tempfile::TempDir) -> (Arc<PresetsFeed>, PresetsFile) {
        let file = PresetsFile::at(dir.path());
        (loaded(&file), file)
    }

    /// The feed of `file`, which it has read.
    fn loaded(file: &PresetsFile) -> Arc<PresetsFeed> {
        let feed = PresetsFeed::load(Some(file.clone()));
        feed.settle();
        feed
    }

    /// Makes the change: why it isn't in the file, if it isn't.
    fn change(feed: &PresetsFeed, change: Change) -> Result<(), String> {
        let mut number = Some(feed.change(change));
        feed.settle();
        feed.failed(&mut number).map_or(Ok(()), Err)
    }

    fn refresh(feed: &PresetsFeed) {
        feed.refresh();
        feed.settle();
    }

    /// The text size of "Mine" as the feed has it.
    fn size(feed: &PresetsFeed) -> Option<f64> {
        let (_, presets) = feed.latest();
        presets.get(&mine(0.0).id).map(|p| p.typography.size)
    }

    #[test]
    fn a_change_is_in_the_feed_and_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let (feed, file) = feed(&dir);
        let (before, _) = feed.latest();
        change(&feed, Change::Add(mine(13.0))).unwrap();
        assert_eq!(size(&feed), Some(13.0));
        assert!(feed.latest().0 > before);
        assert_eq!(file.load().unwrap(), *feed.latest().1);
        assert_eq!(size(&loaded(&file)), Some(13.0));
    }

    #[test]
    fn a_new_version_wakes_and_the_same_presets_do_not() {
        let dir = tempfile::tempdir().unwrap();
        let (feed, _) = feed(&dir);
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = woken.clone();
        let waker: Waker = Arc::new(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        feed.wake(&waker);
        change(&feed, Change::Add(mine(13.0))).unwrap();
        let version = feed.latest().0;
        change(
            &feed,
            Change::Edit {
                old: mine(13.0),
                new: mine(13.0),
            },
        )
        .unwrap();
        refresh(&feed);
        assert_eq!(feed.latest().0, version);
        assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 1);
        // A window that has closed is not woken.
        drop(waker);
        change(
            &feed,
            Change::Edit {
                old: mine(13.0),
                new: mine(14.0),
            },
        )
        .unwrap();
        assert_eq!(size(&feed), Some(14.0));
        assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn a_change_reaches_the_feed_when_the_file_cannot_be_written() {
        let dir = tempfile::tempdir().unwrap();
        // A file where the folder belongs.
        let blocked = dir.path().join("config");
        std::fs::write(&blocked, "").unwrap();
        let file = PresetsFile::at(&blocked);
        let feed = loaded(&file);
        let before = feed.latest().0;
        assert!(change(&feed, Change::Add(mine(13.0))).is_err());
        assert_eq!(size(&feed), Some(13.0));
        assert!(feed.latest().0 > before);
        // It is saved with the next one that can be.
        std::fs::remove_file(&blocked).unwrap();
        let kind = TextKind::Epub;
        change(&feed, Change::Default(kind, mine(0.0).id)).unwrap();
        let saved = file.load().unwrap();
        assert_eq!(saved, *feed.latest().1);
        assert_eq!(saved.default_for(kind), &mine(0.0).id);
    }

    #[test]
    fn without_a_file_a_change_holds_for_the_run() {
        let feed = PresetsFeed::load(None);
        assert!(change(&feed, Change::Add(mine(13.0))).is_err());
        assert_eq!(size(&feed), Some(13.0));
        assert_eq!(feed.trouble(), None);
    }

    #[test]
    fn a_damaged_file_is_left_alone_until_it_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let (_, file) = feed(&dir);
        std::fs::write(file.path(), "not = [toml").unwrap();
        let (feed, _) = feed(&dir);
        assert!(feed.trouble().is_some());
        assert_eq!(*feed.latest().1, Presets::default());
        assert!(change(&feed, Change::Add(mine(13.0))).is_err());
        assert_eq!(size(&feed), Some(13.0));
        let text = std::fs::read_to_string(file.path()).unwrap();
        assert_eq!(text, "not = [toml");
        feed.replace_file();
        feed.settle();
        assert_eq!(feed.trouble(), None);
        assert_eq!(file.load().unwrap(), *feed.latest().1);
        assert_eq!(size(&feed), Some(13.0));
    }

    #[test]
    fn what_another_noido_saved_is_taken_up() {
        let dir = tempfile::tempdir().unwrap();
        let (feed, file) = feed(&dir);
        file.save(&Change::Add(mine(13.0))).unwrap();
        assert_eq!(size(&feed), None);
        refresh(&feed);
        assert_eq!(size(&feed), Some(13.0));
        // Damaged later: what was read before stays.
        std::fs::write(file.path(), "not = [toml").unwrap();
        refresh(&feed);
        assert_eq!(size(&feed), Some(13.0));
        assert!(feed.trouble().is_some());
    }

    /// Waits, for as long as it may take, until the feed is past `version`.
    fn wait_past(feed: &PresetsFeed, version: u64) {
        let start = std::time::Instant::now();
        while feed.latest().0 <= version {
            assert!(start.elapsed().as_secs() < 30, "never taken up");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_change_by_another_process_reaches_this_one() {
        let dir = tempfile::tempdir().unwrap();
        // The first noido to run makes the folder.
        let file = PresetsFile::at(&dir.path().join("noido"));
        let feed = loaded(&file);
        let (woken, wakes) = std::sync::mpsc::channel();
        let waker: Waker = Arc::new(move || {
            let _ = woken.send(());
        });
        feed.wake(&waker);
        feed.watch();
        let version = feed.latest().0;
        file.save(&Change::Add(mine(13.0))).unwrap();
        wait_past(&feed, version);
        assert_eq!(size(&feed), Some(13.0));
        let second = std::time::Duration::from_secs(30);
        wakes.recv_timeout(second).unwrap();
        // It ends with the feed.
        let gone = Arc::downgrade(&feed);
        drop(feed);
        let start = std::time::Instant::now();
        while gone.upgrade().is_some() {
            assert!(start.elapsed().as_secs() < 30, "held by its watch");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn its_own_save_is_not_news() {
        let dir = tempfile::tempdir().unwrap();
        let (feed, file) = feed(&dir);
        feed.watch();
        change(&feed, Change::Add(mine(13.0))).unwrap();
        let version = feed.latest().0;
        // Another's, which is read after its own.
        file.save(&Change::Default(TextKind::Epub, mine(0.0).id))
            .unwrap();
        wait_past(&feed, version);
        assert_eq!(feed.latest().0, version + 1);
    }

    #[test]
    fn a_file_damaged_meanwhile_keeps_the_presets_at_hand() {
        let dir = tempfile::tempdir().unwrap();
        let (feed, file) = feed(&dir);
        change(&feed, Change::Add(mine(13.0))).unwrap();
        feed.watch();
        let version = feed.latest().0;
        std::fs::write(file.path(), "not = [toml").unwrap();
        wait_past(&feed, version);
        assert_eq!(size(&feed), Some(13.0));
        assert!(feed.trouble().is_some());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_linked_from_elsewhere_is_watched_there() {
        let (dir, kept) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let real = PresetsFile::at(kept.path());
        real.save(&Change::Add(mine(13.0))).unwrap();
        let link = PresetsFile::at(dir.path());
        std::os::unix::fs::symlink(real.path(), link.path()).unwrap();
        let feed = loaded(&link);
        feed.watch();
        let version = feed.latest().0;
        let (old, new) = (mine(13.0), mine(14.0));
        real.save(&Change::Edit { old, new }).unwrap();
        wait_past(&feed, version);
        assert_eq!(size(&feed), Some(14.0));
    }
}
