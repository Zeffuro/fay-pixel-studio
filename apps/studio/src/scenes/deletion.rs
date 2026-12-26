use super::{Editor, Project, Scene, Ui, direct_scene, egui, references, removable};
use crate::editing::Dialog;

fn delete_scene(
    doc: &mut Project,
    id: &str,
    expected: &Scene,
    held: Option<&str>,
    cue: usize,
) -> anyhow::Result<usize> {
    anyhow::ensure!(doc.scenes.get(id) == Some(expected), "Scene changed");
    anyhow::ensure!(
        doc.component_users(id).next().is_none(),
        "Scene is still in use"
    );
    if removable(doc, id, held) {
        doc.schedule.forget_scene(id);
        doc.scenes.remove(id);
        doc.scene_library.forget(id);
        doc.scene_order.retain(|key| key != id);
        return Ok(cue);
    }
    let remaining_before = doc
        .playlist()
        .items
        .iter()
        .take(cue)
        .filter(|item| direct_scene(item) != Some(id))
        .count();
    let mut next = doc.clone();
    for list in next.playlists.values_mut() {
        list.items.retain(|item| direct_scene(item) != Some(id));
    }
    next.scenes.remove(id);
    next.scene_library.forget(id);
    next.schedule.forget_scene(id);
    next.scene_order.retain(|key| key != id);
    // Shorter nested loops can exceed the cue limit in a parent playlist.
    for key in next.playlists.keys() {
        pixel_timeline::compile(&next.playlists, key)?;
    }
    *doc = next;
    Ok(remaining_before.min(doc.playlist().items.len().saturating_sub(1)))
}

impl Editor {
    pub(super) fn delete_scene_button(&self, ui: &mut Ui) -> bool {
        crate::toolbar::Icon::Delete
            .enabled(ui, self.lang.t("scene-delete"), !self.connecting())
            .on_disabled_hover_text(self.lang.t("connecting"))
            .clicked()
    }

    pub(super) fn request_scene_deletion(&mut self, id: &str) {
        if let Some(scene) = self.doc.scenes.get(id) {
            self.edit_dialog(Dialog::DeleteScene(id.into(), scene.clone()));
        }
    }

    pub(crate) fn confirm_scene_deletion(
        &mut self,
        ui: &mut Ui,
        id: &str,
        expected: &Scene,
    ) -> bool {
        if self.doc.scenes.get(id) != Some(expected) {
            return true;
        }
        ui.heading(self.lang.t("scene-delete-title"));
        ui.strong(&expected.name);
        ui.weak(id);
        let users = self.doc.component_users(id).collect::<Vec<_>>();
        if !users.is_empty() {
            ui.label(self.lang.t("scene-component-in-use"));
            egui::ScrollArea::vertical()
                .max_height(140.)
                .show(ui, |ui| {
                    for name in users {
                        ui.strong(name);
                    }
                });
            return ui.button(self.lang.t("close")).clicked();
        }
        if self.doc.schedule.references(id) {
            ui.label(self.lang.t("schedule-delete"));
        }
        let names = references(&self.doc, id).collect::<Vec<_>>();
        if !names.is_empty() {
            ui.label(self.lang.t("scene-delete-links"));
            egui::ScrollArea::vertical()
                .max_height(140.)
                .show(ui, |ui| {
                    for name in names {
                        ui.strong(name);
                    }
                });
        }
        ui.label(self.lang.t("scene-delete-files"));
        if self.held.scene_id() == Some(id) {
            ui.weak(self.lang.t("scene-on-air"));
        } else if self.snapshot.playing {
            ui.weak(self.lang.t("scene-delete-playing"));
        }
        ui.separator();
        if !self.delete_scene_button(ui) {
            return false;
        }
        let selected = self.scene_id() == Some(id);
        match delete_scene(&mut self.doc, id, expected, self.held.scene_id(), self.cue) {
            Ok(cue) => {
                self.held.detach_missing(&self.doc);
                self.prune_obs_links();
                self.cue = cue;
                if selected {
                    self.restore_selection();
                }
            }
            Err(error) => self.message = error.to_string(),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_timeline::{Cue, Playlist, Target};

    fn scene() -> Scene {
        Scene {
            name: String::new(),
            layers: vec![],
        }
    }

    fn nested(child: &str, duration_ms: u64) -> Playlist {
        Playlist {
            items: vec![Cue {
                target: Target::Playlist(child.into()),
                duration_ms,
            }],
            looped: true,
            ..Default::default()
        }
    }

    #[test]
    fn removes_all_direct_references_and_preserves_selected_occurrence_and_nested_names() {
        let mut doc = Project::default();
        let id = doc.add_scene(scene(), 1000);
        let keep = doc.add_scene(scene(), 2000);
        super::super::append_reference(&mut doc, &id, 3000).unwrap();
        super::super::append_reference(&mut doc, &keep, 4000).unwrap();
        doc.playlists.insert(id.clone(), doc.playlist().clone());
        doc.playlists.insert("Parent".into(), nested(&id, 1000));
        let cue = delete_scene(&mut doc, &id, &scene(), None, 3).unwrap();
        assert_eq!(cue, 1);
        assert_eq!(doc.playlist().items[cue].duration_ms, 4000);
        assert_eq!(doc.playlists[&id], *doc.playlist());
        assert_eq!(doc.playlists["Parent"], nested(&id, 1000));
        assert!(!doc.scenes.contains_key(&id));
        assert!(doc.scenes.contains_key(&keep));
        assert_eq!(
            delete_scene(&mut doc, &keep, &scene(), None, cue).unwrap(),
            0
        );
        assert!(doc.sequence().unwrap().items().is_empty());
    }

    #[test]
    fn deleting_a_linked_scene_never_dangles_a_hidden_layer() {
        let mut doc = Project::default();
        let child = doc.add_scene(scene(), 1000);
        let parent = doc.insert_scene(scene());
        doc.add_component(&parent, &child).unwrap();
        doc.scenes.get_mut(&parent).unwrap().layers[0].visible = false;
        let original = doc.clone();
        assert!(delete_scene(&mut doc, &child, &scene(), None, 0).is_err());
        assert_eq!(doc, original);
        doc.scenes.get_mut(&parent).unwrap().layers.clear();
        assert!(delete_scene(&mut doc, &child, &scene(), None, 0).is_ok());
    }

    #[test]
    fn refuses_changed_scene_but_allows_confirmed_deletion_of_a_held_scene() {
        let mut doc = Project::default();
        let id = doc.add_scene(scene(), 1000);
        let before = doc.clone();
        let changed = Scene {
            name: "Changed".into(),
            layers: vec![],
        };
        assert!(delete_scene(&mut doc, &id, &changed, Some(&id), 0).is_err());
        assert_eq!(doc, before);
        delete_scene(&mut doc, &id, &scene(), Some(&id), 0).unwrap();
        assert!(doc.scenes.is_empty());
        assert!(doc.playlist().items.is_empty());
    }

    #[test]
    fn deletion_removes_order_entries_before_ids_are_reused() {
        let mut doc = Project::default();
        let keep = doc.insert_scene(scene());
        let unused = doc.insert_scene(scene());
        let linked = doc.add_scene(scene(), 1000);
        doc.scene_order = vec![linked.clone(), unused.clone(), keep.clone()];
        doc.scene_library.folders.insert("Lights".into());
        for id in [&linked, &unused] {
            doc.scene_library.favorites.insert(id.clone());
            doc.scene_library
                .assignments
                .insert(id.clone(), "Lights".into());
        }
        let before = doc.clone();
        delete_scene(&mut doc, &linked, &scene(), None, 0).unwrap();
        assert!(!doc.scene_library.favorites.contains(&linked));
        assert!(!doc.scene_library.assignments.contains_key(&linked));
        assert_eq!(doc.scene_order, [unused.clone(), keep.clone()]);
        delete_scene(&mut doc, &unused, &scene(), None, 0).unwrap();
        assert_eq!(doc.insert_scene(scene()), unused);
        assert!(doc.scene_library.favorites.is_empty());
        assert!(doc.scene_library.assignments.is_empty());
        assert_eq!(before.scene_library.favorites.len(), 2);
        assert_eq!(doc.scene_order, [keep, unused]);
    }

    #[test]
    fn rejects_deletion_that_would_overflow_an_inactive_parent() {
        let mut doc = Project::default();
        let id = doc.add_scene(scene(), 1000);
        doc.add_scene(scene(), 100);
        doc.playlists
            .insert("Parent".into(), nested("Main", 600_000));
        assert!(pixel_timeline::compile(&doc.playlists, "Parent").is_ok());
        let before = doc.clone();
        assert!(delete_scene(&mut doc, &id, &scene(), None, 0).is_err());
        assert_eq!(doc, before);
    }
}
