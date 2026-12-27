//! The open document windows, one per file, in open order.

use std::path::{Component, Path, PathBuf};

use eframe::egui::ViewportId;

/// Open windows, each known by the path it was opened under and by the
/// file's real one.
pub struct Windows<W> {
    entries: Vec<(ViewportId, PathBuf, W)>,
}

impl<W> Windows<W> {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// The window opened under `path`, whatever its real path.
    pub fn id_for(path: &Path) -> ViewportId {
        ViewportId::from_hash_of(path)
    }

    pub fn find(&self, path: &Path) -> Option<ViewportId> {
        self.entries
            .iter()
            .find(|(id, real, _)| real == path || *id == Self::id_for(path))
            .map(|(id, ..)| *id)
    }

    pub fn insert(&mut self, id: ViewportId, path: PathBuf, window: W) {
        self.entries.push((id, path, window));
    }

    /// The file in the window `id` turned out to be `real`.
    pub fn settle(&mut self, id: ViewportId, real: &Path) {
        if let Some((_, path, _)) = self.entries.iter_mut().find(|(i, ..)| *i == id) {
            *path = real.to_path_buf();
        }
    }

    pub fn remove(&mut self, id: ViewportId) -> Option<W> {
        let at = self.entries.iter().position(|(i, ..)| *i == id)?;
        Some(self.entries.remove(at).2)
    }

    pub fn iter(&self) -> impl Iterator<Item = (ViewportId, &W)> {
        self.entries.iter().map(|(id, _, w)| (*id, w))
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        self.entries.iter().map(|(_, p, _)| p.clone()).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The real path: symlinks resolved, else made absolute. It asks the file
    /// system, which can take seconds on a share.
    #[allow(
        clippy::disallowed_methods,
        reason = "the lint is for those who call it"
    )]
    pub fn canonical(path: &Path) -> PathBuf {
        std::fs::canonicalize(path)
            .or_else(|_| std::path::absolute(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

/// `path` made absolute where it can be, with `.` and `..` folded away, and
/// symlinks left as they were written: a path to show, or to look something
/// up by, without asking the file system. The folding is lexical, as Windows'
/// `GetFullPathNameW` is, so a `..` after a symlink names the folder that was
/// written, not the one the link resolves to: this may be another file, so
/// don't open it. A path that cannot be made absolute is folded as given.
pub fn folded(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut kept: Vec<Component> = Vec::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match kept.last() {
                // A name goes back over what `..` follows.
                Some(Component::Normal(_)) => {
                    kept.pop();
                }
                // Above the root there is nothing to go back over.
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => kept.push(component),
            },
            _ => kept.push(component),
        }
    }
    kept.iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    fn add(windows: &mut Windows<i32>, path: PathBuf, window: i32) -> ViewportId {
        let id = Windows::<i32>::id_for(&path);
        windows.insert(id, path, window);
        id
    }

    #[test]
    fn insert_then_find() {
        let mut w = Windows::new();
        let id = add(&mut w, p("/a.pdf"), 1);
        assert_eq!(w.find(&p("/a.pdf")), Some(id));
        assert_eq!(id, Windows::<i32>::id_for(&p("/a.pdf")));
        assert!(!w.is_empty());
    }

    #[test]
    fn a_second_path_is_another_window() {
        let mut w = Windows::new();
        let a = add(&mut w, p("/a.pdf"), 1);
        let b = add(&mut w, p("/b.pdf"), 2);
        assert_ne!(a, b);
        assert_eq!(w.find(&p("/b.pdf")), Some(b));
        assert_eq!(w.iter().count(), 2);
    }

    #[test]
    fn remove_forgets_the_path() {
        let mut w = Windows::new();
        let a = add(&mut w, p("/a.pdf"), 1);
        assert_eq!(w.remove(a), Some(1));
        assert_eq!(w.find(&p("/a.pdf")), None);
        assert!(w.is_empty());
        assert_eq!(w.remove(a), None);
    }

    #[test]
    fn a_settled_window_is_found_by_both_paths() {
        let mut w = Windows::new();
        let id = add(&mut w, p("/link.pdf"), 1);
        w.settle(id, &p("/a.pdf"));
        assert_eq!(w.find(&p("/a.pdf")), Some(id));
        assert_eq!(w.find(&p("/link.pdf")), Some(id));
        assert_eq!(w.paths(), vec![p("/a.pdf")]);
        assert_eq!(w.remove(id), Some(1));
    }

    #[test]
    fn paths_keep_the_open_order() {
        let mut w = Windows::new();
        add(&mut w, p("/b.pdf"), 1);
        add(&mut w, p("/a.pdf"), 2);
        add(&mut w, p("/c.pdf"), 3);
        assert_eq!(w.paths(), vec![p("/b.pdf"), p("/a.pdf"), p("/c.pdf")]);
        let a = Windows::<i32>::id_for(&p("/a.pdf"));
        w.remove(a);
        assert_eq!(w.paths(), vec![p("/b.pdf"), p("/c.pdf")]);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_finds_the_same_window() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("doc.pdf");
        std::fs::write(&file, b"x").unwrap();
        let link = dir.path().join("link.pdf");
        std::os::unix::fs::symlink(&file, &link).unwrap();

        let mut w = Windows::new();
        let id = add(&mut w, Windows::<i32>::canonical(&file), 1);
        assert_eq!(w.find(&Windows::<i32>::canonical(&link)), Some(id));

        // A relative path to the same file.
        let rel = relative_to(&file, &std::env::current_dir().unwrap());
        assert!(rel.is_relative());
        assert_eq!(w.find(&Windows::<i32>::canonical(&rel)), Some(id));
    }

    /// `target` relative to `base`, with `..` as needed.
    #[cfg(unix)]
    fn relative_to(target: &Path, base: &Path) -> PathBuf {
        let t = target.canonicalize().unwrap();
        let b = base.canonicalize().unwrap();
        let t: Vec<_> = t.components().collect();
        let b: Vec<_> = b.components().collect();
        let common = t.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let mut out = PathBuf::new();
        for _ in common..b.len() {
            out.push("..");
        }
        for c in &t[common..] {
            out.push(c);
        }
        out
    }
}
