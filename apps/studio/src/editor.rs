mod composition;
mod playlists;
pub(crate) mod reorder;
use crate::editing::Dialog;
use crate::{Editor, Pending, Tab, artwork::Action, inspector};
use eframe::egui::{self, RichText, Ui, ViewportCommand};
use pixel_show::Project;
use pixel_timeline::{Cue, Playlist, Target};

pub(crate) struct ImportSummary {
    warnings: Vec<String>,
    stages: std::collections::BTreeMap<String, bool>,
}

impl Editor {
    pub fn dirty(&self) -> bool {
        self.imported_from.is_some() || self.saved != self.doc
    }

    pub fn import_report(&mut self, ui: &mut Ui) {
        let Some(report) = &mut self.report else {
            return;
        };
        let mut close = false;
        egui::Modal::new("migration".into()).show(ui.ctx(), |ui| {
            ui.set_width(440.);
            ui.heading(self.lang.t("import-report"));
            ui.label(self.lang.t("imported"));
            egui::ScrollArea::vertical()
                .max_height(280.)
                .show(ui, |ui| {
                    for warning in &report.warnings {
                        ui.label(warning);
                    }
                    if !report.stages.is_empty() {
                        ui.collapsing(self.lang.t("import-football"), |ui| {
                            ui.label(self.lang.t("import-football-hint"));
                            ui.horizontal_wrapped(|ui| {
                                for (key, enabled) in &mut report.stages {
                                    ui.checkbox(
                                        enabled,
                                        crate::football::feed::stage_label(&self.lang, key),
                                    );
                                }
                            });
                            if ui.button(self.lang.t("import-football-apply")).clicked() {
                                self.live_match.options.import_stages(&report.stages);
                                close = true;
                            }
                        });
                    }
                });
            close |= ui.button(self.lang.t("close")).clicked();
        });
        if close {
            self.report = None;
        }
    }

    pub fn start(&mut self, single: bool) {
        let mut project = self.doc.clone();
        if single {
            let Some(item) = crate::scenes::preview_cue(
                &project,
                self.library_scene.as_deref(),
                self.cue,
                self.scene_duration(),
            ) else {
                return;
            };
            *project.playlist_mut() = Playlist {
                items: vec![item],
                ..Default::default()
            };
        }
        self.message.clear();
        self.preview_program(project);
    }

    pub(crate) fn preview_program(&mut self, project: Project) -> bool {
        let running = crate::preview::Timeline::new(&project);
        if let Err(e) = self.player.play(project, vec![]) {
            self.message = e.to_string();
            return false;
        }
        self.running = running;
        self.output = !self.settings.defaults.studio_mode;
        true
    }

    pub fn undo(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.future, &mut self.history)
        } else {
            (&mut self.history, &mut self.future)
        };
        if let Some(doc) = from.pop() {
            if let Some(edit) = &mut self.pixels {
                edit.follow_transform(&self.doc, &doc);
            }
            let removed = self
                .doc
                .scenes
                .keys()
                .any(|id| !doc.scenes.contains_key(id))
                || self
                    .doc
                    .playlists
                    .keys()
                    .any(|id| !doc.playlists.contains_key(id));
            to.push(std::mem::replace(&mut self.doc, doc));
            if removed {
                self.prune_obs_links();
            }
            self.held.detach_missing(&self.doc);
            self.restore_selection();
            self.changed = true;
        }
    }

    pub fn add_media(&mut self, scene: pixel_core::Scene, duration_ms: u64) {
        self.doc.add_scene(scene, duration_ms);
        self.select(self.doc.playlist().items.len() - 1);
    }

    pub fn save(&mut self, save_as: bool) {
        if self.profiles.managed && !self.save_profile() {
            return;
        }
        if self.profiles.managed && !save_as {
            return;
        }
        let mut target = self.path.clone().filter(|_| !save_as);
        if target.is_none() {
            target = rfd::FileDialog::new()
                .add_filter(self.lang.t("show-files"), &["pixelproject", "json"])
                .set_file_name(pixel_show::MANIFEST)
                .save_file();
        }
        if let Some(mut path) = target {
            if path.extension().is_none() {
                path.set_extension("pixelproject");
            }
            if self.imported_from.as_ref().is_some_and(|source| {
                source == &path
                    || (path.exists() && source.canonicalize().ok() == path.canonicalize().ok())
            }) {
                self.message = self.lang.t("save-copy");
                return;
            }
            match self.doc.save(&path) {
                Ok(()) => {
                    if self.profiles.managed {
                        self.message.clear();
                        return;
                    }
                    self.imported_from = None;
                    self.path = Some(path);
                    self.saved = self.doc.clone();
                    self.message.clear();
                }
                Err(e) => self.message = e.to_string(),
            }
        }
    }

    pub fn confirm(&mut self, ui: &mut Ui, scenes_active: bool) {
        if self.pending.is_none() || self.transferring() {
            return;
        }
        if let Some(editor) = &mut self.pixels {
            self.pending = None;
            editor.error = self.lang.t("art-finish");
            self.focus = Some(Tab::Drawing);
            ui.ctx().request_repaint();
            return;
        }
        if self.profiles.managed {
            self.save_profile();
        }
        let mut proceed = !self.dirty();
        if !proceed {
            egui::Modal::new("discard".into()).show(ui.ctx(), |ui| {
                ui.heading(self.lang.t("unsaved"));
                ui.horizontal(|ui| {
                    if ui.button(self.lang.t("cancel")).clicked() {
                        self.pending = None
                    }
                    if ui.button(self.lang.t("save")).clicked() {
                        self.save(false);
                        proceed = !self.dirty();
                    }
                    if ui.button(self.lang.t("discard")).clicked() {
                        proceed = true;
                    }
                });
                if !self.message.is_empty() {
                    ui.label(&self.message);
                }
            });
        }
        if !proceed {
            return;
        }
        let Some(pending) = self.pending.take() else {
            return;
        };
        self.video.cancel();
        self.media_prompt = None;
        self.dialog = None;
        let mut imported = None;
        let managed = matches!(pending, Pending::Profile(_) | Pending::CreateProfile(..));
        let (project, path) = match pending {
            Pending::Profile(id) => match self.profiles.select(id, &self.devices.startup) {
                Ok(doc) => (doc, None),
                Err(e) => {
                    self.message = format!("{e:#}");
                    return;
                }
            },
            Pending::CreateProfile(name, sample) => match self.new_profile(name, sample) {
                Ok(doc) => (doc, None),
                Err(e) => {
                    self.message = format!("{e:#}");
                    return;
                }
            },
            Pending::Close => {
                self.closing = true;
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            Pending::Import(path) => {
                match pixel_show::migration::import_with_pixels(
                    &path,
                    pixel_sources::art::normalize,
                ) {
                    Ok(report) => {
                        imported = Some(path);
                        self.report = Some(ImportSummary {
                            warnings: report.warnings,
                            stages: report.football_stages,
                        });
                        (report.project, None)
                    }
                    Err(e) => {
                        self.message = format!("{e:#}");
                        return;
                    }
                }
            }
            Pending::Open(path) => match Project::load(&path) {
                Ok(doc) => (doc, Some(path)),
                Err(e) => {
                    self.message = format!("{e:#}");
                    return;
                }
            },
        };
        self.player.stop();
        self.stopped = None;
        self.devices.cancel();
        self.stream.reset_output();
        self.imported_from = imported;
        self.profiles.managed = managed;
        self.preview.clear();
        self.broadcast.reset_automation();
        self.preflight = Default::default();
        self.insights = Default::default();
        self.doc = project;
        if self.imported_from.is_some() {
            crate::schedule::disarm(&mut self.doc);
        }
        self.live_match.release_schedule();
        self.load_schedule();
        self.saved = self.doc.clone();
        self.path = path;
        self.history.clear();
        self.future.clear();
        self.football = Default::default();
        self.select(0);
        if scenes_active {
            self.show_scenes();
        }
        self.message.clear();
        ui.ctx().request_repaint();
    }

    pub fn playlist_ui(&mut self, ui: &mut Ui) {
        let mut selected = self.doc.selected.clone();
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("show-list")
                .selected_text(&selected)
                .width((ui.available_width() - 70.).max(60.))
                .truncate()
                .show_ui(ui, |ui| {
                    for key in self.doc.playlists.keys() {
                        ui.selectable_value(&mut selected, key.clone(), key);
                    }
                });
            if ui
                .button("+")
                .on_hover_text(self.lang.t("add-list"))
                .clicked()
            {
                self.edit_dialog(Dialog::Playlist(None));
            }
            if Action::Remove.button(ui, 25., !self.connecting(), &self.lang.t("delete-list")) {
                self.edit_dialog(Dialog::DeletePlaylist(
                    self.doc.selected.clone(),
                    self.doc.playlist().clone(),
                ));
            }
        });
        if selected != self.doc.selected {
            self.doc.selected = selected;
            self.select(0);
        }
        ui.horizontal_wrapped(|ui| {
            let list = self.doc.playlist_mut();
            ui.checkbox(&mut list.looped, self.lang.t("repeat"));
            ui.add(
                egui::DragValue::new(&mut list.limit_ms)
                    .range(0..=3600000)
                    .speed(100)
                    .suffix(" ms"),
            )
            .on_hover_text(self.lang.t("limit"));
            if self.doc.playlists.len() > 1 {
                ui.menu_button(self.lang.t("nest"), |ui| {
                    for key in self.doc.playlists.keys().cloned().collect::<Vec<_>>() {
                        if key != self.doc.selected && ui.button(&key).clicked() {
                            self.doc.playlist_mut().items.push(Cue {
                                target: Target::Playlist(key),
                                duration_ms: self.settings.defaults.cue_ms,
                            });
                            if let Err(e) = self.doc.sequence() {
                                self.doc.playlist_mut().items.pop();
                                self.message = e.to_string();
                            } else {
                                self.select(self.doc.playlist().items.len() - 1)
                            }
                            ui.close();
                        }
                    }
                });
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !self.doc.playlist().items.is_empty(),
                    egui::Button::new(self.lang.t("rehearse")),
                )
                .on_hover_text(self.lang.t("rehearse-hint"))
                .clicked()
            {
                self.rehearse(None);
            }
            self.playlist_actions(ui);
        });
        composition::transition(ui, &self.lang, &mut self.doc.playlist_mut().transition);
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("playlist-rows")
            .min_scrolled_height(64.)
            .show(ui, |ui| self.playlist_rows(ui));
    }

    fn playlist_rows(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 2.;
        let mut selection = None;
        let mut context = None;
        let mut preview = None;
        for (i, cue) in self.doc.playlist().items.iter().enumerate() {
            let name = match &cue.target {
                Target::Scene(id) => self
                    .doc
                    .scenes
                    .get(id)
                    .filter(|s| !s.name.trim().is_empty())
                    .map_or_else(|| id.clone(), |s| s.name.clone()),
                Target::Playlist(key) => format!("[{}] {key}", self.lang.t("playlist")),
            };
            let held = matches!(&cue.target, Target::Scene(id) if self.held.scene_id() == Some(id.as_str()));
            let text = format!("{:02}    {}", i + 1, name);
            let mut label = RichText::new(text);
            if held
                || (self.snapshot.playing
                    && !self.held.active()
                    && i == self.snapshot.index
                    && self.running.matches_row(&self.doc, i))
            {
                label = label.color(crate::theme::accent(ui))
            }
            let selected = self.library_scene.is_none() && self.cue == i;
            let tag = match &cue.target {
                Target::Scene(id) => self.delivery_tag(id, Some(cue.duration_ms)),
                _ => String::new(),
            };
            let row = crate::scenes::scene_row(
                ui,
                (&self.doc.selected, i),
                selected,
                label,
                held,
                tag,
                egui::Sense::click(),
            );
            row.context_menu(|ui| {
                ui.strong(&name);
                if ui.button(self.lang.t("rehearse-cue")).clicked() {
                    preview = Some(i);
                    ui.close();
                }
                for (key, op) in [("duplicate", Action::Copy), ("remove", Action::Remove)] {
                    if ui.button(self.lang.t(key)).clicked() {
                        context = Some(op);
                        selection = Some(i);
                        ui.close();
                    }
                }
            });
            if row.clicked() {
                selection = Some(i);
            }
            if held {
                row.on_hover_text(self.lang.t("scene-held"));
            }
        }
        if let Some(i) = preview {
            self.rehearse(Some(i));
        }
        if let Some(i) = selection {
            if context.is_none() {
                self.pick_scene(|editor| editor.select(i));
            } else {
                self.select(i);
            }
        }
        let count = self.doc.playlist().items.len();
        if count == 0 {
            ui.weak(self.lang.t("empty"));
        } else if self.library_scene.is_none()
            && self.cue < count
            && let Some(op) = self.order_buttons(ui, self.cue, count).or(context)
        {
            let i = self.cue;
            let index = match op {
                Action::Up => {
                    self.doc.playlist_mut().items.swap(i, i - 1);
                    i - 1
                }
                Action::Down => {
                    self.doc.playlist_mut().items.swap(i, i + 1);
                    i + 1
                }
                Action::Copy => {
                    let mut cue = self.doc.playlist().items[i].clone();
                    if let Target::Scene(id) = &cue.target
                        && let Some(s) = self.doc.scenes.get(id).cloned()
                    {
                        cue.target = Target::Scene(self.doc.insert_scene(s));
                    }
                    self.doc.playlist_mut().items.insert(i + 1, cue);
                    i + 1
                }
                Action::Remove => {
                    self.doc.playlist_mut().items.remove(i);
                    i
                }
            };
            self.select(index);
        }
        ui.separator();
        self.scene_creation(ui, false);
    }

    fn order_buttons(&self, ui: &mut Ui, index: usize, len: usize) -> Option<Action> {
        let mut result = None;
        ui.horizontal(|ui| {
            let width = ((ui.available_width() - 3. * ui.spacing().item_spacing.x) / 4.).max(19.);
            for (op, key, enabled) in [
                (Action::Up, "up", index > 0),
                (Action::Down, "down", index + 1 < len),
                (Action::Copy, "duplicate", true),
                (Action::Remove, "remove", true),
            ] {
                if op.button(ui, width, enabled, &self.lang.t(key)) {
                    result = Some(op)
                }
            }
        });
        result
    }

    pub fn layers_ui(&mut self, ui: &mut Ui) {
        let Some(id) = self.scene_id().map(String::from) else {
            ui.weak(self.lang.t("empty"));
            return;
        };
        let Some(scene) = self.doc.scenes.get(&id) else {
            return;
        };
        let name = if scene.name.trim().is_empty() {
            &id
        } else {
            &scene.name
        };
        ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
        if self.layer_buttons(ui, &id) {
            return;
        }
        let components: Vec<_> = self.doc.scenes[&id]
            .layers
            .iter()
            .map(|l| {
                let child = l.component_id()?;
                let name = &self.doc.scenes.get(child)?.name;
                Some(format!(
                    "{} · {}",
                    self.lang.t("scene-component"),
                    if name.is_empty() { child } else { name }
                ))
            })
            .collect();
        let scene = self.doc.scenes.get_mut(&id).unwrap();
        let mut context = None;
        let mut rename = None;
        let count = scene.layers.len();
        ui.separator();
        ui.spacing_mut().item_spacing.y = 2.;
        let mut rows = Vec::with_capacity(scene.layers.len());
        for (i, layer) in scene.layers.iter_mut().enumerate().rev() {
            let response = ui.push_id((&id, i), |ui| {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut layer.visible, "")
                        .on_hover_text(self.lang.t("visible"));
                    let label = self.lang.t(if layer.locked {
                        "inspector-unlock"
                    } else {
                        "inspector-lock"
                    });
                    crate::artwork::lock_button(ui, &mut layer.locked, &label);
                    let title = components[i].clone().unwrap_or_else(|| {
                        self.registry
                            .get(&layer.kind)
                            .map_or_else(|| layer.kind.clone(), |d| self.lang.t(d.title))
                    });
                    let name = crate::editing::layer_label(layer, &title);
                    let row = ui.add_sized(
                        [ui.available_width(), 24.],
                        reorder::button(i == self.layer, name),
                    );
                    reorder::start(&row, &id, i, layer);
                    row.context_menu(|ui| {
                        ui.strong(crate::editing::layer_label(layer, &title));
                        if let Some(op) = crate::editing::layer::menu(
                            ui,
                            &self.lang,
                            layer,
                            i,
                            count,
                            self.copied_transform.is_some(),
                        ) {
                            context = Some((i, op));
                        }
                    });
                    if row.double_clicked() && !layer.locked {
                        rename = Some(Dialog::Rename(id.clone(), i, layer.clone()));
                    }
                    if row.clicked()
                        || row.secondary_clicked()
                        || row.drag_started_by(egui::PointerButton::Primary)
                    {
                        self.layer = i;
                        self.output = false;
                        self.focus = Some(Tab::Inspector);
                    }
                })
            });
            rows.push(response.response.rect);
        }
        if let Some(index) = reorder::finish(ui, &id, &rows, &mut scene.layers) {
            self.layer = index;
            self.output = false;
        }
        let count = scene.layers.len();
        let i = self.layer;
        if let Some(dialog) = rename {
            self.edit_dialog(dialog);
        } else if let Some((index, op)) = context {
            self.layer_command(&id, index, op);
        } else if i < count
            && let Some(op) = self.order_buttons(ui, count - 1 - i, count)
        {
            self.apply_layer(&id, i, op);
        }
    }

    pub fn properties(&mut self, ui: &mut Ui) {
        let size = self.doc.wall().map(|w| w.size()).unwrap_or((64, 16));
        let cue = self.cue;
        if self.library_scene.is_none()
            && let Some(item) = self.doc.playlist_mut().items.get_mut(cue)
        {
            inspector::row(ui, &self.lang.t("duration"), |ui| {
                ui.add_sized(
                    [ui.available_width(), 23.],
                    egui::DragValue::new(&mut item.duration_ms)
                        .speed(50)
                        .range(100..=3600000)
                        .suffix(" ms"),
                );
            });
        }
        let Some(id) = self.scene_id().map(String::from) else {
            return;
        };
        if self.library_scene.is_none()
            && ui
                .small_button(self.lang.t("fit-scene-time"))
                .on_hover_text(self.lang.t("fit-scene-hint"))
                .clicked()
        {
            match self.doc.prepare(&self.registry, &id) {
                Ok(scene) => match scene.suggested_duration_ms() {
                    Some(ms) if ms <= 3_600_000 => {
                        self.doc.playlist_mut().items[cue].duration_ms = ms.max(100);
                        self.message.clear();
                    }
                    Some(_) => self.message = self.lang.t("fit-scene-limit"),
                    None => self.message = self.lang.t("fit-scene-none"),
                },
                Err(e) => self.message = format!("{e:#}"),
            }
        }
        if self.library_scene.is_some() {
            self.scene_references(ui, &id);
        }
        if let Some(child) = self.doc.scenes[&id]
            .layers
            .get(self.layer)
            .and_then(|layer| layer.component_id())
            && let Some(scene) = self.doc.scenes.get(child)
            && ui
                .button(format!(
                    "{} ↗ {}",
                    self.lang.t("scene-component"),
                    scene.name
                ))
                .clicked()
        {
            let id = child.to_owned();
            self.pick_scene(|editor| editor.select_library(id));
            return;
        }
        let panel_layer = self.panel_layer(&id) == Some(self.layer);
        self.scene_delivery(ui, &id);
        if let Some(scene) = self.doc.scenes.get_mut(&id) {
            inspector::row(ui, &self.lang.t("scene-name"), |ui| {
                ui.add(egui::TextEdit::singleline(&mut scene.name).desired_width(f32::INFINITY));
            });
            ui.separator();
            if let Some(layer) = scene.layers.get_mut(self.layer) {
                let action = ui
                    .push_id((&id, self.layer), |ui| {
                        if layer.kind == crate::audio::ID {
                            self.audio.inspector(ui, &self.lang);
                        }
                        if layer.kind == crate::football::prematch::ID && !layer.locked {
                            self.live_match
                                .fixture_inspector(ui, &self.lang, &mut layer.settings);
                        }
                        inspector::inspector(
                            ui,
                            &self.lang,
                            &self.registry,
                            layer,
                            size,
                            panel_layer,
                        )
                    })
                    .inner;
                if action.configure {
                    self.focus = Some(Tab::Widgets);
                    if layer.kind == "weather" {
                        self.settings.board = Some("weather");
                    } else if layer.kind == "social" {
                        self.settings.board = Some("social");
                        self.social
                            .configure(layer.settings["platform"].as_str().unwrap_or("YouTube"));
                    }
                }
                if action.pixels {
                    self.open_pixels(&id, Some(self.layer));
                } else if action.refresh_metric {
                    let settings = layer.settings.clone();
                    self.refresh_metric(&settings);
                } else if action.prefer_text {
                    self.settings.prefer_text(&self.registry, &layer.settings);
                    self.message = self.lang.t("text-default-saved");
                } else if let Some(request) = action.media {
                    let target =
                        crate::video::Target::Replace(id, self.layer, Box::new(layer.clone()));
                    self.request_media(vec![request.path], target, request.choice);
                } else if action.rename {
                    let dialog = Dialog::Rename(id, self.layer, layer.clone());
                    self.edit_dialog(dialog);
                }
            } else {
                ui.weak(self.lang.t("select-layer"));
            }
        }
    }
}
