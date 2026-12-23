//! The typeset presets: the two that come with noido, the reader's own,
//! and which one a document gets.

use crate::Typography;

/// Names a preset for good, whatever it is called.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PresetId(pub String);

/// A named way to typeset a document.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub id: PresetId,
    pub name: String,
    pub typography: Typography,
}

/// What kind of text a typeset document is: each has a default preset.
/// Plain text counts as markdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextKind {
    Epub,
    Markdown,
}

/// Every preset, and the ones that new documents get.
#[derive(Clone, Debug, PartialEq)]
pub struct Presets {
    /// The built-in ones, then the reader's in the order they were made.
    all: Vec<Preset>,
    epub: PresetId,
    markdown: PresetId,
}

impl PresetId {
    pub fn pocketbook() -> Self {
        Self("pocketbook".to_owned())
    }

    pub fn a4() -> Self {
        Self("a4".to_owned())
    }

    /// Whether it is one that comes with noido, which stays as it is.
    pub fn is_built_in(&self) -> bool {
        matches!(&*self.0, "pocketbook" | "a4")
    }
}

impl Default for Presets {
    fn default() -> Self {
        let preset = |id, name: &str, typography| Preset {
            id,
            name: name.to_owned(),
            typography,
        };
        Self {
            all: vec![
                preset(
                    PresetId::pocketbook(),
                    "Pocketbook",
                    Typography::pocketbook(),
                ),
                preset(PresetId::a4(), "A4", Typography::a4()),
            ],
            epub: built_in_default(TextKind::Epub),
            markdown: built_in_default(TextKind::Markdown),
        }
    }
}

fn built_in_default(kind: TextKind) -> PresetId {
    match kind {
        TextKind::Epub => PresetId::pocketbook(),
        TextKind::Markdown => PresetId::a4(),
    }
}

impl Presets {
    /// The built-in presets, then the reader's in the order they were made.
    pub fn all(&self) -> impl Iterator<Item = &Preset> {
        self.all.iter()
    }

    pub fn get(&self, id: &PresetId) -> Option<&Preset> {
        self.all.iter().find(|preset| preset.id == *id)
    }

    /// The preset that new documents of this kind get; always one there is.
    pub fn default_for(&self, kind: TextKind) -> &PresetId {
        match kind {
            TextKind::Epub => &self.epub,
            TextKind::Markdown => &self.markdown,
        }
    }

    /// Makes `id` the default, if there is such a preset.
    pub fn set_default(&mut self, kind: TextKind, id: PresetId) {
        if self.get(&id).is_none() {
            return;
        }
        match kind {
            TextKind::Epub => self.epub = id,
            TextKind::Markdown => self.markdown = id,
        }
    }

    /// Adds a preset under an `id` not used before, with a number after its
    /// name if that is taken.
    pub fn add(&mut self, id: PresetId, name: &str, typography: Typography) {
        if self.get(&id).is_some() {
            return;
        }
        let name = match name.trim() {
            "" => "Preset",
            name => name,
        };
        self.all.push(Preset {
            name: self.free_name(name, &id),
            id,
            typography: typography.fitted(),
        });
    }

    /// Renames one of the reader's presets, if `name` isn't blank.
    pub fn rename(&mut self, id: &PresetId, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let name = self.free_name(name, id);
        if let Some(preset) = self.own(id) {
            preset.name = name;
        }
    }

    pub fn change(&mut self, id: &PresetId, typography: Typography) {
        if let Some(preset) = self.own(id) {
            preset.typography = typography.fitted();
        }
    }

    /// Deletes one of the reader's presets; where it was a default, that is
    /// the built-in one again.
    pub fn delete(&mut self, id: &PresetId) {
        if id.is_built_in() {
            return;
        }
        self.all.retain(|preset| preset.id != *id);
        for kind in [TextKind::Epub, TextKind::Markdown] {
            if self.default_for(kind) == id {
                self.set_default(kind, built_in_default(kind));
            }
        }
    }

    /// The preset to typeset a document with whose state names `chosen`:
    /// the default for its kind if that one is gone.
    pub fn resolve(&self, kind: TextKind, chosen: Option<&PresetId>) -> &Preset {
        chosen
            .and_then(|id| self.get(id))
            .or_else(|| self.get(self.default_for(kind)))
            .expect("a default is a preset there is")
    }

    /// The preset `id` if it is one the reader can change.
    fn own(&mut self, id: &PresetId) -> Option<&mut Preset> {
        self.all
            .iter_mut()
            .find(|preset| preset.id == *id && !id.is_built_in())
    }

    /// `name`, or if a preset other than `id` has it, with the first number
    /// after it that makes it free.
    fn free_name(&self, name: &str, id: &PresetId) -> String {
        let taken = |name: &str| self.all.iter().any(|p| p.name == name && p.id != *id);
        if !taken(name) {
            return name.to_owned();
        }
        (2..)
            .map(|n| format!("{name} {n}"))
            .find(|name| !taken(name))
            .expect("there are more numbers than presets")
    }
}

/// The preset a document's state is to name: the one it names already,
/// though it may be gone; for one that was `seen` before there were
/// presets, how it was typeset then; the default for a new one.
pub fn preset_of(
    saved: Option<PresetId>,
    seen: bool,
    kind: TextKind,
    presets: &Presets,
) -> PresetId {
    match saved {
        Some(id) => id,
        None if seen => PresetId::pocketbook(),
        None => presets.default_for(kind).clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TextKind::{Epub, Markdown};

    fn id(name: &str) -> PresetId {
        PresetId(name.to_owned())
    }

    /// The built-in presets and one of the reader's, "Mine", as `x`.
    fn with_mine() -> Presets {
        let mut presets = Presets::default();
        presets.add(id("x"), "Mine", Typography::a4());
        presets
    }

    fn name<'a>(presets: &'a Presets, of: &str) -> &'a str {
        &presets.get(&id(of)).unwrap().name
    }

    #[test]
    fn the_built_in_ones_come_first() {
        let names: Vec<String> = with_mine().all().map(|p| p.name.clone()).collect();
        assert_eq!(names, ["Pocketbook", "A4", "Mine"]);
    }

    #[test]
    fn new_documents_get_the_default_of_their_kind() {
        let mut presets = with_mine();
        assert_eq!(preset_of(None, false, Epub, &presets), id("pocketbook"));
        assert_eq!(preset_of(None, false, Markdown, &presets), id("a4"));
        presets.set_default(Epub, id("x"));
        assert_eq!(preset_of(None, false, Epub, &presets), id("x"));
        assert_eq!(preset_of(None, false, Markdown, &presets), id("a4"));
    }

    #[test]
    fn a_document_from_before_presets_keeps_pocketbook() {
        let presets = Presets::default();
        assert_eq!(preset_of(None, true, Markdown, &presets), id("pocketbook"));
    }

    #[test]
    fn a_document_keeps_the_preset_it_names() {
        let presets = with_mine();
        let saved = Some(id("x"));
        assert_eq!(preset_of(saved, true, Epub, &presets), id("x"));
        assert_eq!(presets.resolve(Epub, Some(&id("x"))).name, "Mine");
    }

    #[test]
    fn a_lost_preset_is_still_named_and_resolves_to_the_default() {
        let mut presets = with_mine();
        let lost = preset_of(Some(id("gone")), true, Markdown, &presets);
        assert_eq!(lost, id("gone"));
        assert_eq!(presets.resolve(Markdown, Some(&lost)).id, id("a4"));
        presets.set_default(Markdown, id("x"));
        assert_eq!(presets.resolve(Markdown, Some(&lost)).id, id("x"));
    }

    #[test]
    fn a_default_that_does_not_exist_is_not_taken() {
        let mut presets = Presets::default();
        presets.set_default(Epub, id("gone"));
        assert_eq!(presets, Presets::default());
    }

    #[test]
    fn names_are_unique() {
        let mut presets = with_mine();
        presets.add(id("y"), "A4", Typography::a4());
        presets.add(id("z"), "A4", Typography::a4());
        assert_eq!((name(&presets, "y"), name(&presets, "z")), ("A4 2", "A4 3"));
        presets.rename(&id("y"), "A4 2");
        assert_eq!(name(&presets, "y"), "A4 2");
        presets.rename(&id("y"), "Mine");
        assert_eq!(name(&presets, "y"), "Mine 2");
    }

    #[test]
    fn a_name_has_no_blanks_around_it_and_is_not_empty() {
        let mut presets = with_mine();
        presets.rename(&id("x"), "  Large print ");
        assert_eq!(name(&presets, "x"), "Large print");
        presets.rename(&id("x"), "  ");
        assert_eq!(name(&presets, "x"), "Large print");
        presets.add(id("y"), "", Typography::a4());
        assert!(!name(&presets, "y").is_empty());
    }

    #[test]
    fn a_change_is_kept_within_the_limits() {
        let mut presets = with_mine();
        let changed = Typography {
            size: 900.0,
            ..Typography::a4()
        };
        presets.change(&id("x"), changed.clone());
        assert_eq!(presets.get(&id("x")).unwrap().typography, changed.fitted());
    }

    #[test]
    fn built_in_presets_cannot_be_changed() {
        let mut presets = with_mine();
        presets.rename(&id("a4"), "Mine too");
        presets.change(&id("a4"), Typography::pocketbook());
        presets.delete(&id("a4"));
        assert_eq!(presets, with_mine());
    }

    #[test]
    fn deleting_a_default_brings_the_built_in_one_back() {
        for (kind, built_in) in [(Epub, "pocketbook"), (Markdown, "a4")] {
            let mut presets = with_mine();
            presets.set_default(kind, id("x"));
            presets.delete(&id("x"));
            assert_eq!(presets.get(&id("x")), None);
            assert_eq!(presets.default_for(kind), &id(built_in));
        }
    }
}
