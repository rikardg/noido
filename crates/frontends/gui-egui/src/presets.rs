//! The typeset presets as every window of the process has them.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::thread;
use std::time::Instant;

use noido_core::Presets;
use noido_settings::{Change, PresetsFile};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};

use crate::watch::{Debounce, QUIET, Waker, concerns};

/// The presets, and the file they are kept in. What the reader changes holds
/// for this run even when it can't be saved, and is saved with the next
/// change that can.
pub struct PresetsFeed {
    file: Option<PresetsFile>,
    now: Mutex<Now>,
    /// Held while the file is read or written, so that what is read is not
    /// taken for the presets after a later change. `now` is not: a window
    /// that only asks for the presets never waits for a disk.
    using_file: Mutex<()>,
    wakers: Mutex<Vec<Weak<dyn Fn() + Send + Sync>>>,
    /// Tells the thread that watches the file; it ends with this.
    watcher: Mutex<Option<RecommendedWatcher>>,
}

#[derive(Default)]
struct Now {
    version: u64,
    presets: Arc<Presets>,
    /// Why the file isn't used.
    trouble: Option<String>,
    /// Changes that aren't in the file.
    unsaved: Vec<Change>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl PresetsFeed {
    /// The presets in `file`; without one, changes hold for this run only.
    pub fn load(file: Option<PresetsFile>) -> Arc<Self> {
        let feed = Self {
            file,
            now: Mutex::default(),
            using_file: Mutex::default(),
            wakers: Mutex::default(),
            watcher: Mutex::default(),
        };
        feed.refresh();
        Arc::new(feed)
    }

    /// Takes up what another noido saves, from now on. Where the file can't
    /// be watched, it is still read before each change.
    pub fn watch(self: &Arc<Self>) {
        let Some(file) = &self.file else { return };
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
            *lock(&self.watcher) = Some(watcher);
        }
    }

    /// The presets, and a number that goes up when they change.
    pub fn latest(&self) -> (u64, Arc<Presets>) {
        let now = lock(&self.now);
        (now.version, now.presets.clone())
    }

    /// Why the file isn't used, if it can't be: the built-in presets are
    /// then.
    pub fn trouble(&self) -> Option<String> {
        lock(&self.now).trouble.clone()
    }

    /// Calls `waker` at each new version, for as long as its owner has it.
    pub fn wake(&self, waker: &Waker) {
        lock(&self.wakers).push(Arc::downgrade(waker));
    }

    /// Makes the change for this run, and in the file. The error says why it
    /// isn't there.
    pub fn change(&self, change: Change) -> Result<(), String> {
        let _using_file = lock(&self.using_file);
        let mut unsaved = lock(&self.now).unsaved.clone();
        unsaved.push(change);
        let Some(file) = &self.file else {
            self.keep(unsaved);
            return Err("there is no folder to save presets in".to_owned());
        };
        let mut saved = Ok(());
        while let Some(change) = unsaved.first() {
            match file.save(change) {
                Ok(presets) => {
                    unsaved.remove(0);
                    self.publish(Some(presets), &unsaved, None);
                }
                Err(e) => {
                    saved = Err(e.to_string());
                    break;
                }
            }
        }
        self.keep(unsaved);
        saved
    }

    /// The presets with the `unsaved` changes made in them as well.
    fn keep(&self, unsaved: Vec<Change>) {
        let trouble = self.trouble();
        self.publish(None, &unsaved, trouble);
    }

    /// Shows the presets a file holds, or those shown now, with the changes
    /// that aren't in it, to every window.
    fn publish(&self, saved: Option<Presets>, unsaved: &[Change], trouble: Option<String>) {
        let mut now = lock(&self.now);
        let mut presets = saved.unwrap_or_else(|| (*now.presets).clone());
        for change in unsaved {
            change.apply(&mut presets);
        }
        now.unsaved = unsaved.to_vec();
        if presets == *now.presets && trouble == now.trouble {
            return;
        }
        now.presets = Arc::new(presets);
        now.trouble = trouble;
        now.version += 1;
        drop(now);
        lock(&self.wakers).retain(|waker| {
            let waker = waker.upgrade();
            if let Some(wake) = &waker {
                wake();
            }
            waker.is_some()
        });
    }

    /// Writes the presets of this run over a file that can't be used.
    pub fn replace_file(&self) -> Result<(), String> {
        let _using_file = lock(&self.using_file);
        let Some(file) = &self.file else {
            return Ok(());
        };
        let (_, presets) = self.latest();
        file.replace(&presets).map_err(|e| e.to_string())?;
        self.publish(None, &[], None);
        Ok(())
    }

    /// Reads the file again, which another noido may have written.
    pub fn refresh(&self) {
        let _using_file = lock(&self.using_file);
        let Some(file) = &self.file else { return };
        let loaded = file.load();
        let unsaved = lock(&self.now).unsaved.clone();
        match loaded {
            Ok(presets) => self.publish(Some(presets), &unsaved, None),
            Err(e) => {
                let trouble = format!("{}: {e}", file.path().display());
                if self.trouble().as_ref() != Some(&trouble) {
                    eprintln!("noido: cannot read presets: {trouble}");
                }
                self.publish(None, &unsaved, Some(trouble));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use noido_core::{Preset, PresetId, TextKind, Typography};

    use super::*;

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
        (PresetsFeed::load(Some(file.clone())), file)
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
        feed.change(Change::Add(mine(13.0))).unwrap();
        assert_eq!(size(&feed), Some(13.0));
        assert!(feed.latest().0 > before);
        assert_eq!(file.load().unwrap(), *feed.latest().1);
        assert_eq!(size(&PresetsFeed::load(Some(file))), Some(13.0));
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
        feed.change(Change::Add(mine(13.0))).unwrap();
        let version = feed.latest().0;
        feed.change(Change::Edit {
            old: mine(13.0),
            new: mine(13.0),
        })
        .unwrap();
        feed.refresh();
        assert_eq!(feed.latest().0, version);
        assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 1);
        // A window that has closed is not woken.
        drop(waker);
        feed.change(Change::Edit {
            old: mine(13.0),
            new: mine(14.0),
        })
        .unwrap();
        assert_eq!(size(&feed), Some(14.0));
        assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(lock(&feed.wakers).is_empty());
    }

    #[test]
    fn a_change_reaches_the_feed_when_the_file_cannot_be_written() {
        let dir = tempfile::tempdir().unwrap();
        // A file where the folder belongs.
        let blocked = dir.path().join("config");
        std::fs::write(&blocked, "").unwrap();
        let file = PresetsFile::at(&blocked);
        let feed = PresetsFeed::load(Some(file.clone()));
        let before = feed.latest().0;
        assert!(feed.change(Change::Add(mine(13.0))).is_err());
        assert_eq!(size(&feed), Some(13.0));
        assert!(feed.latest().0 > before);
        // It is saved with the next one that can be.
        std::fs::remove_file(&blocked).unwrap();
        let kind = TextKind::Epub;
        feed.change(Change::Default(kind, mine(0.0).id)).unwrap();
        let saved = file.load().unwrap();
        assert_eq!(saved, *feed.latest().1);
        assert_eq!(saved.default_for(kind), &mine(0.0).id);
    }

    #[test]
    fn without_a_file_a_change_holds_for_the_run() {
        let feed = PresetsFeed::load(None);
        assert!(feed.change(Change::Add(mine(13.0))).is_err());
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
        assert!(feed.change(Change::Add(mine(13.0))).is_err());
        assert_eq!(size(&feed), Some(13.0));
        let text = std::fs::read_to_string(file.path()).unwrap();
        assert_eq!(text, "not = [toml");
        feed.replace_file().unwrap();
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
        feed.refresh();
        assert_eq!(size(&feed), Some(13.0));
        // Damaged later: what was read before stays.
        std::fs::write(file.path(), "not = [toml").unwrap();
        feed.refresh();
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
        let feed = PresetsFeed::load(Some(file.clone()));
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
        feed.change(Change::Add(mine(13.0))).unwrap();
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
        feed.change(Change::Add(mine(13.0))).unwrap();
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
        let feed = PresetsFeed::load(Some(link));
        feed.watch();
        let version = feed.latest().0;
        let (old, new) = (mine(13.0), mine(14.0));
        real.save(&Change::Edit { old, new }).unwrap();
        wait_past(&feed, version);
        assert_eq!(size(&feed), Some(14.0));
    }
}
