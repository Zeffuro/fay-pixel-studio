use super::{Cue, Dialog, Editor, Project, Tab, Target, Ui, egui};
use anyhow::{Context, Result, ensure};
use std::collections::{HashMap, HashSet};

pub enum Content {
    Duplicate { original: String, independent: bool },
    Cue { cue: Cue, independent: bool },
    Independent { index: usize },
}

#[derive(Default)]
struct Copies {
    scenes: HashMap<String, String>,
    lists: HashMap<String, String>,
}

pub(crate) fn unique(base: String, used: &mut HashSet<String>) -> String {
    if used.insert(base.clone()) {
        return base;
    }
    let stem = base
        .strip_suffix(')')
        .and_then(|s| s.rsplit_once(" ("))
        .filter(|(name, n)| {
            used.contains(*name)
                && n.parse::<usize>()
                    .is_ok_and(|i| (2..=used.len()).contains(&i))
        })
        .map_or(base.as_str(), |(name, _)| name);
    (2..)
        .map(|i| format!("{stem} ({i})"))
        .find(|s| used.insert(s.clone()))
        .unwrap()
}

fn playlist_copy_name(doc: &Project, original: &str) -> String {
    let reserved = doc.schedule.cues().filter_map(|cue| match &cue.target {
        Target::Playlist(key) => Some(key),
        Target::Scene(_) => None,
    });
    let mut names = doc.playlists.keys().chain(reserved).cloned().collect();
    unique(original.into(), &mut names)
}

pub(super) fn copy_name(doc: &Project, id: &str) -> String {
    let base = doc
        .scenes
        .get(id)
        .map(|s| s.name.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(id);
    unique(
        base.to_owned(),
        &mut doc
            .scenes
            .values()
            .map(|s| s.name.trim().to_owned())
            .chain([base.to_owned()])
            .collect(),
    )
}

pub(super) fn clone_scene(doc: &mut Project, id: &str) -> Result<String> {
    Copies::default().scene(doc, id)
}

impl Copies {
    fn scene(&mut self, doc: &mut Project, id: &str) -> Result<String> {
        if let Some(copy) = self.scenes.get(id) {
            return Ok(copy.clone());
        }
        let mut scene = doc
            .scenes
            .get(id)
            .context("Scene no longer exists")?
            .clone();
        scene.name = copy_name(doc, id);
        let copy = doc.insert_scene(pixel_core::Scene {
            name: scene.name.clone(),
            layers: vec![],
        });
        self.scenes.insert(id.to_owned(), copy.clone());
        for layer in &mut scene.layers {
            if let Some(link) = layer.component_id() {
                let child = self.scene(doc, link)?;
                layer.settings["id"] = child.into();
            }
        }
        doc.scenes.insert(copy.clone(), scene);
        if let Some(folder) = doc.scene_library.assignments.get(id).cloned() {
            doc.scene_library.assignments.insert(copy.clone(), folder);
        }
        Ok(copy)
    }

    fn target(&mut self, doc: &mut Project, target: &Target) -> Result<Target> {
        Ok(match target {
            Target::Scene(id) => Target::Scene(self.scene(doc, id)?),
            Target::Playlist(key) => {
                if let Some(copy) = self.lists.get(key) {
                    return Ok(Target::Playlist(copy.clone()));
                }
                let name = playlist_copy_name(doc, key);
                self.list(doc, key, &name, true)?;
                Target::Playlist(name)
            }
        })
    }

    fn list(
        &mut self,
        doc: &mut Project,
        original: &str,
        name: &str,
        independent: bool,
    ) -> Result<()> {
        let mut list = doc
            .playlists
            .get(original)
            .context("Playlist no longer exists")?
            .clone();
        self.lists.insert(original.into(), name.into());
        doc.playlists.insert(name.into(), Default::default());
        if independent {
            for cue in &mut list.items {
                cue.target = self.target(doc, &cue.target)?;
            }
        }
        doc.playlists.insert(name.into(), list);
        Ok(())
    }
}

fn place(
    doc: &mut Project,
    name: &str,
    new: bool,
    content: Option<&Content>,
    insert: Option<usize>,
) -> Result<usize> {
    ensure!(
        !name.trim().is_empty() && doc.playlists.contains_key(name) != new,
        "Playlist changed"
    );
    doc.validate()?;
    let mut next = doc.clone();
    if new {
        next.playlists.insert(name.into(), Default::default());
    }
    next.selected = name.into();
    let mut index = 0;
    match content {
        Some(Content::Duplicate {
            original,
            independent,
        }) => {
            ensure!(new, "Choose a new playlist name");
            Copies::default().list(&mut next, original, name, *independent)?;
        }
        Some(Content::Cue { cue, independent }) => {
            let mut cue = cue.clone();
            if *independent {
                cue.target = Copies::default().target(&mut next, &cue.target)?;
            }
            let end = next.playlist().items.len();
            index = insert.unwrap_or(end);
            ensure!(index <= end, "Invalid cue position");
            if let Target::Scene(id) = &cue.target
                && index == end
            {
                crate::scenes::append_reference(&mut next, id, cue.duration_ms)?;
            } else {
                next.playlist_mut().items.insert(index, cue);
            }
        }
        Some(Content::Independent { index: row }) => {
            ensure!(!new && doc.selected == name, "Playlist changed");
            index = *row;
            let source = doc
                .playlist()
                .items
                .get(index)
                .context("Cue no longer exists")?;
            let copy = Copies::default().target(&mut next, &source.target)?;
            next.playlist_mut().items[index].target = copy;
        }
        None => ensure!(new, "Expected a new playlist"),
    }
    next.validate()?;
    ensure!(next.fits_project_file(), "Project too large");
    *doc = next;
    Ok(index)
}

impl Editor {
    pub(super) fn duplicate_playlist(&mut self) {
        let original = self.doc.selected.clone();
        let name = playlist_copy_name(&self.doc, &original);
        self.edit_dialog(Dialog::Playlist(Some(Content::Duplicate {
            original,
            independent: false,
        })));
        self.filter = name;
    }

    pub(crate) fn new_playlist_dialog(
        &mut self,
        ui: &mut Ui,
        mut content: Option<&mut Content>,
    ) -> bool {
        let duplicate = matches!(content, Some(Content::Duplicate { .. }));
        let label = self
            .lang
            .t(if duplicate { "copy-list" } else { "add-list" });
        ui.heading(&label);
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .desired_width(f32::INFINITY)
                .hint_text(self.lang.t("list-name")),
        );
        if self.focus_filter {
            field.request_focus();
            self.focus_filter = false;
        }
        if let Some(Content::Duplicate { independent, .. }) = content.as_deref_mut() {
            ui.checkbox(independent, self.lang.t("copy-independent"));
            ui.weak(self.lang.t(if *independent {
                "copy-separate"
            } else {
                "copy-linked"
            }));
        }
        let name = self.filter.trim().to_owned();
        let valid = !name.is_empty() && !self.doc.playlists.contains_key(&name);
        if !name.is_empty() && !valid {
            ui.weak(self.lang.t("list-exists"));
        }
        if ui.add_enabled(valid, egui::Button::new(label)).clicked()
            || (valid && field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
        {
            self.place_cue(name, true, content.as_deref(), None);
            return true;
        }
        false
    }

    fn place_cue(
        &mut self,
        name: String,
        new: bool,
        content: Option<&Content>,
        insert: Option<usize>,
    ) {
        match place(&mut self.doc, &name, new, content, insert) {
            Ok(index) => {
                if !matches!(content, Some(Content::Independent { .. }))
                    || self.library_scene.is_some()
                    || self.cue != index
                {
                    self.select(index);
                }
                self.focus = Some(Tab::Playlist);
                self.message.clear();
            }
            Err(err) => self.message = err.to_string(),
        }
    }

    pub(crate) fn make_independent(&mut self, index: usize) {
        self.place_cue(
            self.doc.selected.clone(),
            false,
            Some(&Content::Independent { index }),
            None,
        );
    }

    pub(super) fn duplicate_row(&mut self, index: usize) {
        let cue = self.doc.playlist().items[index].clone();
        let content = Content::Cue {
            cue,
            independent: true,
        };
        self.place_cue(
            self.doc.selected.clone(),
            false,
            Some(&content),
            Some(index + 1),
        );
    }

    pub(crate) fn send_cue(&mut self, cue: Cue, (name, independent): (String, bool)) {
        let content = Content::Cue { cue, independent };
        if name.is_empty() {
            self.edit_dialog(Dialog::Playlist(Some(content)));
        } else {
            self.place_cue(name, false, Some(&content), None);
        }
    }

    pub(crate) fn destination_menu(&self, ui: &mut Ui) -> Option<(String, bool)> {
        let mut result = None;
        for (independent, key, hint) in [
            (false, "scene-add-to-playlist", "copy-linked"),
            (true, "copy-to-playlist", "copy-separate"),
        ] {
            crate::toolbar::Icon::AddToList.menu(ui, self.lang.t(key), |ui| {
                ui.weak(self.lang.t(hint));
                if let Some(name) = self.playlist_targets(ui) {
                    result = Some((name, independent));
                }
            });
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_core::{Layer, Scene, TransitionStyle};
    use pixel_timeline::Playlist;
    use serde_json::json;

    #[test]
    fn copying_a_copy_continues_the_sequence() {
        let mut names =
            HashSet::from(["Winter".into(), "Winter (2026)".into(), "NYE (2026)".into()]);
        let second = unique("Winter".into(), &mut names);
        assert_eq!(unique(second, &mut names), "Winter (3)");
        assert_eq!(
            unique("Winter (2026)".into(), &mut names),
            "Winter (2026) (2)"
        );
    }

    fn sample() -> Project {
        let mut doc = Project::default();
        let tile = doc.insert_scene(Scene {
            name: "Badge".into(),
            layers: vec![Layer::new("solid", json!({}))],
        });
        let id = doc.add_scene(
            Scene {
                name: "Score".into(),
                layers: vec![Layer::new("scene", json!({"id":tile}))],
            },
            4560,
        );
        let nested = Playlist {
            items: vec![Cue {
                target: Target::Scene(id),
                duration_ms: 7890,
            }],
            ..Default::default()
        };
        doc.playlists.insert("Nested".into(), nested);
        let list = doc.playlist_mut();
        list.items.push(Cue {
            target: Target::Playlist("Nested".into()),
            duration_ms: 7890,
        });
        list.looped = true;
        list.limit_ms = 24900;
        list.transition.style = TransitionStyle::Fade;
        doc
    }

    #[test]
    fn linked_playlist_preserves_all_settings_and_deep_copy_preserves_shared_targets() -> Result<()>
    {
        let mut doc = sample();
        let original = doc.playlist().clone();
        let duplicate = |independent| Content::Duplicate {
            original: "Main".into(),
            independent,
        };
        place(&mut doc, "Linked", true, Some(&duplicate(false)), None)?;
        assert_eq!(doc.playlist(), &original);
        assert_eq!(doc.scenes.len(), 2);
        place(&mut doc, "Independent", true, Some(&duplicate(true)), None)?;
        let list = doc.playlist();
        assert_eq!(doc.playlists["Main"], original);
        assert_eq!(
            (list.looped, list.limit_ms, list.transition),
            (true, 24900, original.transition)
        );
        assert_eq!(doc.scenes.len(), 4);
        let Target::Scene(copy) = &list.items[0].target else {
            panic!()
        };
        let Target::Playlist(child) = &list.items[1].target else {
            panic!()
        };
        assert_ne!(child, "Nested");
        assert_ne!(copy, "scene-2");
        assert_eq!(doc.playlists[child].items[0].target, list.items[0].target);
        assert_ne!(doc.scenes[copy].layers[0].component_id(), Some("scene-1"));
        assert_eq!(
            doc.scenes["scene-2"].layers[0].component_id(),
            Some("scene-1")
        );
        doc.validate()
    }

    #[test]
    fn generated_names_skip_missing_scheduled_targets() -> Result<()> {
        use pixel_show::schedule::{CalendarEvent, Timed};
        let mut doc = sample();
        let missing = |n| Cue {
            target: Target::Playlist(format!("Nested ({n})")),
            duration_ms: 1000,
        };
        doc.schedule.base.push(missing(2));
        doc.schedule.timed.push(Timed {
            cue: missing(3),
            days: pixel_timeline::Days::EveryDay,
            minute: 5,
            enabled: false,
        });
        doc.schedule.calendar.push(CalendarEvent {
            at: "2027-01-01 00:00:00".into(),
            yearly: true,
            protect: false,
            enabled: true,
            cue: missing(4),
        });
        let before = doc.schedule.clone();
        assert_eq!(playlist_copy_name(&doc, "Nested"), "Nested (5)");
        place(
            &mut doc,
            "Main",
            false,
            Some(&Content::Independent { index: 1 }),
            None,
        )?;
        assert_eq!(doc.playlist().items[1].target, missing(5).target);
        assert_eq!(doc.schedule, before);
        assert_eq!(doc.playlists.len(), 3);
        Ok(())
    }

    #[test]
    fn making_one_occurrence_independent_preserves_other_links_and_timing() -> Result<()> {
        let mut doc = sample();
        let repeated = doc.playlist().items[0].clone();
        doc.playlist_mut().items.push(repeated.clone());
        let before = doc.clone();
        let detach = |doc: &mut Project, index| {
            place(
                doc,
                "Main",
                false,
                Some(&Content::Independent { index }),
                None,
            )
        };
        assert!(detach(&mut doc, 3).is_err());
        assert_eq!(doc, before);
        assert_eq!(detach(&mut doc, 2)?, 2);
        let list = doc.playlist();
        assert_eq!(list.items.len(), 3);
        assert_eq!(list.items[..2], before.playlist().items[..2]);
        assert_eq!(list.items[2].duration_ms, repeated.duration_ms);
        let Target::Scene(copy) = &list.items[2].target else {
            panic!()
        };
        assert_ne!(list.items[2].target, repeated.target);
        assert_ne!(doc.scenes[copy].layers[0].component_id(), Some("scene-1"));
        assert_eq!(detach(&mut doc, 1)?, 1);
        let Target::Playlist(key) = &doc.playlist().items[1].target else {
            panic!()
        };
        assert_ne!(key, "Nested");
        assert_ne!(doc.playlists[key].items[0].target, repeated.target);
        assert_eq!(doc.playlists["Nested"], before.playlists["Nested"]);
        assert_eq!(doc.playlist().items[1].duration_ms, 7890);
        doc.validate()
    }

    #[test]
    fn copy_to_new_and_link_to_existing_keep_duration_and_reject_cycles_atomically() -> Result<()> {
        let mut doc = sample();
        let original = doc.playlist().items[0].clone();
        let item = |independent| Content::Cue {
            cue: original.clone(),
            independent,
        };
        place(&mut doc, "Other", true, Some(&item(true)), None)?;
        assert_eq!(doc.playlist().items[0].duration_ms, 4560);
        assert_ne!(doc.playlist().items[0].target, original.target);
        place(&mut doc, "Other", false, Some(&item(false)), None)?;
        assert_eq!(doc.playlist().items[1], original);
        let before = doc.clone();
        let cycle = Content::Cue {
            cue: before.playlists["Main"].items[1].clone(),
            independent: false,
        };
        assert!(place(&mut doc, "Nested", false, Some(&cycle), None).is_err());
        assert_eq!(doc, before);
        assert!(place(&mut doc, "Main", true, Some(&item(true)), None).is_err());
        assert_eq!(doc, before);
        Ok(())
    }
}
