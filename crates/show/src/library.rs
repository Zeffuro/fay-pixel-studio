use anyhow::{Result, ensure};
use pixel_core::Scene;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneLibrary {
    pub folders: BTreeSet<String>,
    pub assignments: BTreeMap<String, String>,
    pub favorites: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub templates: BTreeSet<String>,
}

impl SceneLibrary {
    pub(super) fn is_empty(&self) -> bool {
        self.folders.is_empty()
            && self.assignments.is_empty()
            && self.favorites.is_empty()
            && self.templates.is_empty()
    }

    fn valid_name(name: &str) -> bool {
        !name.is_empty()
            && name.trim() == name
            && !name.contains(char::is_control)
            && name.chars().nth(64).is_none()
    }

    pub(super) fn validate(&self, scenes: &BTreeMap<String, Scene>) -> Result<()> {
        ensure!(
            self.folders.iter().all(|name| Self::valid_name(name)),
            "Invalid scene folder"
        );
        ensure!(
            self.assignments
                .iter()
                .all(|(id, name)| scenes.contains_key(id) && self.folders.contains(name))
                && self
                    .favorites
                    .iter()
                    .chain(&self.templates)
                    .all(|id| scenes.contains_key(id)),
            "Invalid scene library reference"
        );
        Ok(())
    }

    pub fn available(&self, name: &str) -> bool {
        Self::valid_name(name) && !self.folders.contains(name)
    }

    pub fn rename(&mut self, old: &str, new: &str) -> bool {
        if !self.available(new) || !self.folders.remove(old) {
            return false;
        }
        self.folders.insert(new.into());
        for folder in self.assignments.values_mut().filter(|name| *name == old) {
            *folder = new.into();
        }
        true
    }

    pub fn remove_folder(&mut self, name: &str) {
        self.folders.remove(name);
        self.assignments.retain(|_, folder| folder != name);
    }

    pub fn forget(&mut self, id: &str) {
        self.assignments.remove(id);
        self.favorites.remove(id);
        self.templates.remove(id);
    }
}

#[test]
fn template_marks_round_trip_and_do_not_survive_deleted_scenes() -> Result<()> {
    let mut doc = crate::Project::default();
    let id = doc.insert_scene(Scene {
        name: "Example".into(),
        layers: vec![],
    });
    let original = serde_json::to_value(&doc)?;
    assert!(original.get("scene_library").is_none());
    doc.scene_library.templates.insert(id.clone());
    let mut loaded: crate::Project = serde_json::from_slice(&serde_json::to_vec(&doc)?)?;
    assert_eq!(doc, loaded);
    loaded.validate()?;
    loaded.scenes.remove(&id);
    assert!(loaded.validate().is_err());
    loaded.scene_library.forget(&id);
    assert!(loaded.scene_library.is_empty());
    loaded.validate()?;
    assert!(
        serde_json::from_value::<crate::Project>(original)?
            .scene_library
            .templates
            .is_empty()
    );
    Ok(())
}
