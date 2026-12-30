use crate::{Editor, toolbar::Icon};
use eframe::egui::{self, RichText, Ui};
use pixel_core::Scene;
use pixel_show::Project;
use pixel_timeline::{Cue, Target};

mod deletion;
mod library;
mod reorder;
mod toolbar;

pub fn scene_row(
    ui: &mut Ui,
    key: impl egui::AsId,
    selected: bool,
    label: RichText,
    playing: bool,
    delivery: String,
    sense: egui::Sense,
) -> egui::Response {
    let row = ui.add_sized(
        [ui.available_width(), 24.],
        egui::Button::selectable(selected, "")
            .left_text(label)
            .right_text(RichText::new(delivery).small().weak())
            .sense(sense)
            .truncate(),
    );
    if playing {
        let r = row.rect.shrink(3.);
        ui.painter()
            .vline(r.left(), r.y_range(), (2., crate::theme::accent(ui)));
    }
    if selected {
        let last = egui::Id::new("selected-scene-row");
        let key = egui::Id::new(key);
        if ui.data(|data| data.get_temp::<egui::Id>(last)) != Some(key) {
            ui.data_mut(|data| data.insert_temp(last, key));
            row.scroll_to_me(None);
        }
    }
    row
}

fn direct_scene(cue: &Cue) -> Option<&str> {
    match &cue.target {
        Target::Scene(id) => Some(id),
        Target::Playlist(_) => None,
    }
}

fn matching_cue(doc: &Project, id: &str, current: usize) -> usize {
    let rows = &doc.playlist().items;
    if rows.get(current).and_then(direct_scene) == Some(id) {
        return current;
    }
    rows.iter()
        .position(|cue| direct_scene(cue) == Some(id))
        .unwrap_or_else(|| current.min(rows.len().saturating_sub(1)))
}

pub fn preview_cue(
    doc: &Project,
    library: Option<&str>,
    row: usize,
    duration_ms: u64,
) -> Option<Cue> {
    match library {
        Some(id) => doc.scenes.contains_key(id).then(|| Cue {
            target: Target::Scene(id.to_owned()),
            duration_ms,
        }),
        None => doc.playlist().items.get(row).cloned(),
    }
}

pub(crate) fn append_reference(
    doc: &mut Project,
    id: &str,
    duration_ms: u64,
) -> anyhow::Result<()> {
    anyhow::ensure!(doc.scenes.contains_key(id), "Missing scene {id}");
    doc.playlist_mut().items.push(Cue {
        target: Target::Scene(id.to_owned()),
        duration_ms,
    });
    if let Err(error) = doc.validate() {
        doc.playlist_mut().items.pop();
        return Err(error);
    }
    Ok(())
}

fn occurrences<'a>(doc: &'a Project, name: &str, id: &'a str) -> impl Iterator<Item = usize> + 'a {
    doc.playlists[name]
        .items
        .iter()
        .enumerate()
        .filter_map(move |(i, cue)| (direct_scene(cue) == Some(id)).then_some(i))
}

pub(crate) fn references<'a>(doc: &'a Project, id: &'a str) -> impl Iterator<Item = &'a str> {
    doc.playlists
        .keys()
        .map(String::as_str)
        .filter(move |key| occurrences(doc, key, id).next().is_some())
}

fn removable(doc: &Project, id: &str, held: Option<&str>) -> bool {
    held != Some(id) && references(doc, id).next().is_none()
}

impl Editor {
    pub fn scene_id(&self) -> Option<&str> {
        let id = self.library_scene.as_deref().or_else(|| {
            self.doc
                .playlist()
                .items
                .get(self.cue)
                .and_then(direct_scene)
        })?;
        self.doc.scenes.contains_key(id).then_some(id)
    }

    pub fn scene_duration(&self) -> u64 {
        if self.library_scene.is_none()
            && let Some(cue) = self.doc.playlist().items.get(self.cue)
        {
            return cue.duration_ms;
        }
        self.library_scene
            .as_ref()
            .and_then(|id| self.doc.scenes.get(id))
            .and_then(crate::video::library_duration)
            .unwrap_or(self.settings.defaults.cue_ms)
    }

    fn select_top_layer(&mut self) {
        self.output = false;
        self.layer = self
            .scene_id()
            .map_or(0, |id| self.doc.scenes[id].layers.len().saturating_sub(1));
    }

    pub fn select(&mut self, cue: usize) {
        self.library_scene = None;
        self.cue = cue.min(self.doc.playlist().items.len().saturating_sub(1));
        self.select_top_layer();
    }

    pub fn select_library(&mut self, id: String) {
        if self.doc.scenes.contains_key(&id) {
            self.library_scene = Some(id);
            self.select_top_layer();
        }
    }

    pub(crate) fn pick_scene(&mut self, select: impl FnOnce(&mut Self)) {
        let previous = (self.focus, self.output);
        select(self);
        if self.scene_id().is_some() {
            (self.focus, self.output) = previous;
            if self.settings.defaults.scene_canvas || self.settings.defaults.studio_mode {
                self.output = false;
                self.focus_canvas = true;
            }
        }
    }

    pub fn show_scenes(&mut self) {
        if let Some(id) = self.scene_id() {
            self.library_scene = Some(id.to_owned());
        } else if let Some(id) = self.doc.scene_ids().first() {
            self.select_library((*id).into());
        }
    }

    pub fn show_playlist(&mut self) {
        if let Some(id) = self.library_scene.take() {
            let row = matching_cue(&self.doc, &id, self.cue);
            if self.doc.playlist().items.get(row).and_then(direct_scene) == Some(&id) {
                self.cue = row;
            } else {
                self.select(row);
            }
        }
    }

    pub fn restore_selection(&mut self) {
        self.cue = self
            .cue
            .min(self.doc.playlist().items.len().saturating_sub(1));
        if self.scene_id().is_none()
            && (self.library_scene.is_some() || self.doc.playlist().items.is_empty())
        {
            self.library_scene = self.doc.scene_ids().into_iter().next().map(str::to_owned);
        }
        self.select_top_layer();
    }

    pub fn insert_media(&mut self, scene: Scene) {
        let id = self.doc.insert_scene(scene);
        self.select_library(id);
    }

    pub fn scene_creation(&mut self, ui: &mut Ui, library: bool) {
        ui.horizontal_wrapped(|ui| {
            if library {
                ui.spacing_mut().item_spacing.x = 3.;
            }
            let action = |ui: &mut Ui, icon: Icon, label| {
                if library {
                    icon.compact(ui, label, true)
                } else {
                    icon.button(ui, label)
                }
            };
            if action(ui, Icon::New, self.lang.t("add-scene")).clicked() {
                let name = format!("{} {}", self.lang.t("add-scene"), self.doc.scenes.len() + 1);
                let scene = Scene {
                    name,
                    layers: vec![],
                };
                if library {
                    let id = self.doc.insert_scene(scene);
                    self.select_library(id);
                } else {
                    self.doc.add_scene(scene, self.settings.defaults.cue_ms);
                    self.select(self.doc.playlist().items.len() - 1);
                }
            }
            if action(ui, Icon::Media, self.lang.t("import"))
                .on_hover_text(self.lang.t("video-hint"))
                .clicked()
                && let Some(paths) = self.media_dialog().pick_files()
            {
                let target = if library {
                    crate::video::Target::Library
                } else {
                    crate::video::Target::Playlist(self.doc.selected.clone())
                };
                self.import_media(paths, target);
            }
            self.templates_menu(ui, library);
            if library && self.scene_id().is_some() {
                self.scene_actions(ui);
                if Icon::Delete
                    .compact(ui, self.lang.t("scene-delete"), !self.connecting())
                    .on_disabled_hover_text(self.lang.t("connecting"))
                    .clicked()
                    && let Some(id) = self.scene_id().map(str::to_owned)
                {
                    self.request_scene_deletion(&id);
                }
            }
        });
    }

    pub fn scene_references(&mut self, ui: &mut Ui, id: &str) -> bool {
        let names = references(&self.doc, id).collect::<Vec<_>>();
        let library = self.library_scene.is_some();
        if names.is_empty() {
            if library {
                ui.weak(self.lang.t("scene-unused"));
            }
            return false;
        }
        if !library && names.len() == 1 && occurrences(&self.doc, names[0], id).nth(1).is_none() {
            return false;
        }
        let mut selected = None;
        let mut detach = false;
        egui::ComboBox::from_id_salt(("scene-links", id))
            .selected_text(format!("{} ({})", self.lang.t("scene-linked"), names.len()))
            .width(ui.available_width())
            .truncate()
            .show_ui(ui, |ui| {
                if !library {
                    if ui
                        .button(self.lang.t("copy-unlink"))
                        .on_hover_text(self.lang.t("copy-separate"))
                        .clicked()
                    {
                        detach = true;
                        ui.close();
                    }
                    ui.separator();
                }
                for name in names {
                    for i in occurrences(&self.doc, name, id) {
                        let current = !library && name == self.doc.selected && self.cue == i;
                        if ui
                            .selectable_label(current, format!("{:02}    {name}", i + 1))
                            .clicked()
                        {
                            selected = Some((name.to_owned(), i));
                            ui.close();
                        }
                    }
                }
            });
        if let Some((name, index)) = selected {
            self.doc.selected = name;
            self.library_scene = None;
            self.cue = index;
            ui.data_mut(|data| data.remove::<egui::Id>(egui::Id::new("selected-scene-row")));
            self.focus = Some(crate::Tab::Playlist);
            return true;
        }
        if detach {
            self.make_independent(self.cue);
        }
        detach
    }

    pub(crate) fn playlist_targets(&self, ui: &mut Ui) -> Option<String> {
        for key in self.doc.playlists.keys() {
            if ui
                .selectable_label(*key == self.doc.selected, key)
                .clicked()
            {
                ui.close();
                return Some(key.clone());
            }
        }
        ui.separator();
        if ui.button(self.lang.t("add-list")).clicked() {
            ui.close();
            return Some(String::new());
        }
        None
    }

    fn append_to(&mut self, id: &str, destination: (String, bool)) {
        let duration_ms = self
            .doc
            .scenes
            .get(id)
            .and_then(crate::video::library_duration)
            .unwrap_or(self.settings.defaults.cue_ms);
        self.send_cue(
            Cue {
                target: Target::Scene(id.into()),
                duration_ms,
            },
            destination,
        );
    }

    pub fn scenes_ui(&mut self, ui: &mut Ui) {
        let mut browser = library::Browser::load(ui, self);
        let previous_count = self.doc.scenes.len();
        self.scene_creation(ui, true);
        if self.doc.scenes.len() > previous_count {
            browser.created(self);
        }
        if let Some(id) = self.scene_id().map(str::to_owned) {
            let live = (!self.settings.defaults.studio_mode && self.held.scene_id() == Some(&id))
                .then_some(&mut self.held);
            let menu = toolbar::playlist_row(ui, &self.lang, live, &self.doc.selected);
            if let Some(name) = egui::Popup::menu(&menu)
                .show(|ui| {
                    ui.strong(&self.doc.scenes[&id].name);
                    self.destination_menu(ui)
                })
                .and_then(|result| result.inner)
            {
                self.append_to(&id, name);
            }
        }
        ui.separator();
        let reset_scroll = browser.controls(ui, self);
        if self.doc.scenes.is_empty() {
            ui.weak(self.lang.t("empty"));
        }
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("scene-rows")
            .min_scrolled_height(64.);
        if reset_scroll {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show(ui, |ui| {
            let mut selected = None;
            let mut append = None;
            let mut delete = None;
            let mut rename = None;
            let mut template = None;
            let mut mark = None;
            let current = self.scene_id();
            ui.spacing_mut().item_spacing.y = 3.;
            let all = self.doc.scene_ids();
            let ids = browser.filtered(&self.doc, &all);
            if ids.is_empty() && !all.is_empty() {
                ui.weak(self.lang.t("library-empty"));
            }
            let mut rows = Vec::with_capacity(ids.len());
            for (index, &id) in ids.iter().enumerate() {
                let scene = &self.doc.scenes[id];
                let name = if scene.name.trim().is_empty() {
                    id
                } else {
                    &scene.name
                };
                let held = self.held.scene_id() == Some(id);
                let playing = self.snapshot.playing
                    && self.snapshot.event.is_none()
                    && self.running.playing_id(self.snapshot.index) == Some(id);
                let label = if held || playing {
                    RichText::new(name).color(crate::theme::accent(ui))
                } else {
                    RichText::new(name)
                };
                let row = ui
                    .horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.;
                        browser.star(ui, &self.lang, &self.doc.scene_library, id);
                        reorder::row(
                            ui,
                            id,
                            index,
                            current == Some(id),
                            label,
                            held || playing,
                            self.delivery_tag(id, None),
                        )
                    })
                    .inner;
                rows.push(row.rect);
                row.context_menu(|ui| {
                    ui.strong(name);
                    browser.move_menu(ui, &self.lang, &self.doc.scene_library, id);
                    if ui.button(self.lang.t("scene-rename")).clicked() {
                        rename = Some(crate::editing::Dialog::RenameScene(
                            id.into(),
                            scene.name.clone(),
                        ));
                        ui.close();
                    }
                    let mut marked = self.doc.scene_library.templates.contains(id);
                    if ui
                        .checkbox(&mut marked, self.lang.t("scene-template-mark"))
                        .changed()
                    {
                        mark = Some((id.to_owned(), marked));
                        ui.close();
                    }
                    if ui.button(self.lang.t("scene-template-create")).clicked() {
                        template = Some(id.to_owned());
                        ui.close();
                    }
                    if let Some(destination) = self.destination_menu(ui) {
                        append = Some((id.to_owned(), destination));
                    }
                    ui.separator();
                    if self.delete_scene_button(ui) {
                        delete = Some(id.to_owned());
                        ui.close();
                    }
                });
                if row.clicked() {
                    selected = Some(id.to_owned());
                }
                if let Some(folder) = self.doc.scene_library.assignments.get(id) {
                    row.clone().on_hover_text(format!("{folder} / {name}"));
                }
                if held {
                    row.on_hover_text(self.lang.t("scene-held"));
                }
            }
            if let Some(order) = reorder::finish(ui, &ids, &rows) {
                self.doc.scene_order = reorder::replace_visible(&all, &ids, order);
                return;
            }
            if let Some((id, marked)) = mark {
                self.mark_template(id, marked);
            } else if let Some(id) = template {
                self.start_template(&id, true);
            } else if let Some(dialog) = rename {
                self.edit_dialog(dialog);
            } else if let Some(id) = delete {
                self.request_scene_deletion(&id);
            } else if let Some((id, name)) = append {
                self.append_to(&id, name);
            }
            if let Some(id) = selected {
                self.pick_scene(|editor| {
                    editor.select_library(id);
                    if !editor.settings.defaults.studio_mode
                        && editor.held.active()
                        && !editor.busy()
                    {
                        editor.show_selected();
                    }
                });
            }
        });
        browser.store(ui, self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_timeline::Playlist;

    fn add(doc: &mut Project) -> String {
        doc.insert_scene(Project::media_scene(std::path::Path::new("lights.gif")))
    }

    #[test]
    fn library_media_and_single_preview_are_independent_of_cue_timing() {
        let mut doc = Project::default();
        let id = add(&mut doc);
        assert_eq!(doc.scenes[&id].name, "lights");
        assert_eq!(doc.scenes[&id].layers[0].settings["path"], "lights.gif");
        assert!(doc.playlist().items.is_empty());
        let cue = preview_cue(&doc, Some(&id), usize::MAX, 7600).unwrap();
        assert_eq!(cue.target, Target::Scene(id.clone()));
        assert_eq!(cue.duration_ms, 7600);
        assert!(doc.playlist().items.is_empty());
        append_reference(&mut doc, &id, 1200).unwrap();
        assert_eq!(preview_cue(&doc, None, 0, 7600).unwrap().duration_ms, 1200);
        assert_eq!(preview_cue(&doc, Some(&id), 0, 7600), Some(cue));
        assert!(preview_cue(&doc, Some("removed"), 0, 7600).is_none());
        assert!(preview_cue(&doc, None, 1, 7600).is_none());
    }

    #[test]
    fn returning_to_playlist_preserves_duplicate_occurrence_and_ignores_nested_names() {
        let mut doc = Project::default();
        let first = add(&mut doc);
        let second = add(&mut doc);
        doc.playlists.insert(first.clone(), Playlist::default());
        doc.playlist_mut().items.push(Cue {
            target: Target::Playlist(first.clone()),
            duration_ms: 1000,
        });
        for id in [&first, &second, &first] {
            append_reference(&mut doc, id, 1000).unwrap();
        }
        assert_eq!(doc.scenes.len(), 2);
        assert_eq!(matching_cue(&doc, &first, 3), 3);
        assert_eq!(matching_cue(&doc, &first, 2), 1);
        assert_eq!(matching_cue(&doc, &second, 3), 2);
        assert_eq!(matching_cue(&doc, "removed", usize::MAX), 3);
        assert_eq!(references(&doc, &first).collect::<Vec<_>>(), ["Main"]);
        assert_eq!(
            occurrences(&doc, "Main", &first).collect::<Vec<_>>(),
            [1, 3]
        );
        doc.selected = first.clone();
        assert!(!removable(&doc, &first, None));
        doc.playlists.get_mut("Main").unwrap().items.truncate(1);
        assert!(removable(&doc, &first, None));
        assert!(!removable(&doc, &first, Some(&first)));
        assert_eq!(matching_cue(&doc, &first, usize::MAX), 0);
    }

    #[test]
    fn adding_a_reference_rolls_back_if_an_inactive_parent_cannot_expand() {
        let mut doc = Project::default();
        let id = add(&mut doc);
        doc.playlists.insert(
            "Parent".into(),
            Playlist {
                items: vec![Cue {
                    target: Target::Playlist("Main".into()),
                    duration_ms: 600_000,
                }],
                looped: true,
                ..Default::default()
            },
        );
        let before = doc.clone();
        assert!(pixel_timeline::compile(&doc.playlists, "Parent").is_ok());
        assert!(append_reference(&mut doc, &id, 100).is_err());
        assert_eq!(doc, before);
        assert!(append_reference(&mut doc, "absent", 1000).is_err());
        assert_eq!(doc, before);
    }
}
