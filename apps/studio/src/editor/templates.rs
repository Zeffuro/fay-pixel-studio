use super::copies;
use crate::{Editor, I18n, editing::Dialog, inspector};
use anyhow::{Context, Result, ensure};
use eframe::egui::{self, Ui};
use pixel_core::{Canvas, Control, Layer, Registry, Scene};
use pixel_show::Project;
use pixel_timeline::{Cue, Target};
use std::{
    collections::BTreeMap,
    path::Path,
    thread::JoinHandle,
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

pub(crate) fn preview_registry() -> Result<Registry> {
    // Keep live data and account-backed sources out of draft and public previews.
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    pixel_football::register(&mut registry)?;
    crate::football::score::Scores::default().register(&mut registry)?;
    crate::audio::Audio::new(&mut registry)?;
    crate::music::Music::new(&mut registry)?;
    pixel_sources::Counters::default().register(&mut registry)?;
    pixel_sources::WeatherData::default().register(&mut registry)?;
    Ok(registry)
}

pub struct Template {
    id: String,
    name: String,
    original: BTreeMap<String, Scene>,
    draft: Project,
    opened_on: String,
    playlist: String,
    append: bool,
    duration_ms: u64,
    preview: Preview,
    error: String,
}

impl Template {
    fn new(doc: &Project, id: &str, library: bool, duration_ms: u64) -> Result<Self> {
        doc.validate_components()?;
        let mut draft = Project {
            panels: doc.panels.clone(),
            ..Default::default()
        };
        let mut pending = vec![id];
        while let Some(key) = pending.pop() {
            if draft.scenes.contains_key(key) {
                continue;
            }
            let scene = doc.scenes.get(key).context("Missing template scene")?;
            pending.extend(scene.layers.iter().filter_map(Layer::component_id));
            draft.scenes.insert(key.to_owned(), scene.clone());
        }
        Ok(Self {
            id: id.into(),
            name: copies::copy_name(doc, id),
            original: draft.scenes.clone(),
            draft,
            opened_on: doc.selected.clone(),
            playlist: doc.selected.clone(),
            append: !library,
            duration_ms: duration_ms.clamp(100, 3_600_000),
            preview: Preview {
                refresh: Some(Instant::now()),
                ..Default::default()
            },
            error: String::new(),
        })
    }

    fn create(&self, doc: &Project) -> Result<(Project, String)> {
        ensure!(
            self.original
                .iter()
                .all(|(id, scene)| doc.scenes.get(id) == Some(scene))
                && self.draft.wall()?.size() == doc.wall()?.size()
                && (!self.append || self.opened_on == doc.selected),
            "The template or its destination changed. Reopen the template."
        );
        let mut next = doc.clone();
        // Clone the edited graph in isolation so new IDs are allocated against the current project.
        next.scenes.extend(self.draft.scenes.clone());
        let id = copies::clone_scene(&mut next, &self.id)?;
        next.scenes.extend(self.original.clone());
        let name = self.name.trim();
        ensure!(
            !name.is_empty()
                && !next
                    .scenes
                    .iter()
                    .any(|(key, s)| key != &id && s.name.trim() == name),
            "Choose a different scene name"
        );
        next.scenes.get_mut(&id).context("Missing copy")?.name = name.into();
        if self.append {
            next.selected.clone_from(&self.playlist);
            let list = next
                .playlists
                .get_mut(&self.playlist)
                .context("Missing playlist")?;
            list.items.push(Cue {
                target: Target::Scene(id.clone()),
                duration_ms: self.duration_ms,
            });
        }
        next.validate()?;
        ensure!(next.fits_project_file(), "Project too large");
        Ok((next, id))
    }
}

#[derive(Default)]
struct Preview {
    job: Option<JoinHandle<Result<egui::ColorImage>>>,
    refresh: Option<Instant>,
    texture: Option<egui::TextureHandle>,
    error: String,
}

fn render(mut doc: Project, id: &str) -> Result<egui::ColorImage> {
    for layer in doc.scenes.values_mut().flat_map(|scene| &mut scene.layers) {
        if layer.kind == "text" && layer.settings["input"] == "file" {
            layer.settings["input"] = "literal".into();
        }
    }
    let scene = doc.prepare(&preview_registry()?, id)?;
    let (w, h) = scene.size();
    let mut canvas = Canvas::default();
    scene.render(750, &mut canvas);
    Ok(egui::ColorImage::from_rgb(
        [w as usize, h as usize],
        canvas.rgb.as_flattened(),
    ))
}

impl Preview {
    fn changed(&mut self) {
        self.error.clear();
        self.refresh = Some(Instant::now() + Duration::from_millis(130));
    }

    fn ready(&self) -> bool {
        self.texture.is_some()
            && self.job.is_none()
            && self.refresh.is_none()
            && self.error.is_empty()
    }

    fn poll(&mut self, ui: &Ui, doc: &Project, id: &str) -> Result<()> {
        if self.job.as_ref().is_some_and(|job| job.is_finished()) {
            let result = self.job.take().unwrap().join();
            if self.refresh.is_none() {
                let image = result.map_err(|_| anyhow::anyhow!("Preview worker stopped"))??;
                self.texture = Some(ui.ctx().load_texture(
                    "template",
                    image,
                    egui::TextureOptions::NEAREST,
                ));
            }
        }
        if self.job.is_none() && self.refresh.is_some_and(|when| when <= Instant::now()) {
            self.refresh = None;
            let doc = doc.clone();
            let id = id.to_owned();
            self.job = Some(
                std::thread::Builder::new()
                    .name("Template preview".into())
                    .spawn(move || render(doc, &id))?,
            );
        }
        Ok(())
    }

    fn show(&mut self, ui: &mut Ui, doc: &Project, id: &str) {
        if let Err(e) = self.poll(ui, doc, id) {
            self.texture = None;
            self.error = format!("{e:#}");
        }
        let (w, h) = doc.wall().map_or((64, 16), |wall| wall.size());
        let size = crate::preview::led::mini_size((w, h), egui::vec2(ui.available_width(), 128.));
        let (area, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), size.y + 8.),
            egui::Sense::hover(),
        );
        ui.painter().rect_filled(area, 4., crate::INK);
        if let Some(texture) = &self.texture {
            egui::Image::from_texture(texture)
                .paint_at(ui, egui::Rect::from_center_size(area.center(), size));
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        } else if !self.ready() {
            let at = area.right_top() + egui::vec2(-14., 14.);
            egui::Spinner::default()
                .paint_at(ui, egui::Rect::from_center_size(at, egui::Vec2::splat(18.)));
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
    }
}

fn replace_image(layer: &mut Layer, file: &Path) {
    layer.settings["path"] = file.to_string_lossy().as_ref().into();
    if let Some(values) = layer.settings.as_object_mut() {
        values.remove("video_ms");
    }
}

fn image_field(ui: &mut Ui, lang: &I18n, layer: &mut Layer) -> bool {
    ui.horizontal_wrapped(|ui| {
        if ui.button(lang.t("inspector-browse")).clicked()
            && let Some(file) = rfd::FileDialog::new()
                .add_filter(lang.t("images"), crate::drops::IMAGES)
                .pick_file()
        {
            replace_image(layer, &file);
            return true;
        }
        let path = Path::new(layer.settings["path"].as_str().unwrap_or_default());
        ui.label(path.file_name().unwrap_or_default().to_string_lossy());
        false
    })
    .inner
}

fn fields(ui: &mut Ui, lang: &I18n, registry: &Registry, doc: &mut Project) -> bool {
    let mut changed = false;
    for (id, scene) in &mut doc.scenes {
        for (index, layer) in scene.layers.iter_mut().enumerate() {
            if layer.locked || !layer.is_visible() || !layer.settings.is_object() {
                continue;
            }
            let Some(desc) = registry.get(&layer.kind) else {
                continue;
            };
            let fields: Vec<_> = desc
                .fields
                .iter()
                .filter(|f| {
                    if desc.id == "media" && f.key == "path" {
                        return true;
                    }
                    matches!(f.kind, Control::Text | Control::Color)
                        && inspector::text_visible(&layer.settings, f.key)
                        && !matches!(f.key, "events" | "levels")
                        && (desc.id != crate::audio::ID
                            || crate::audio::field_visible(&layer.settings, f.key))
                })
                .collect();
            if fields.is_empty() {
                continue;
            }
            ui.push_id((id, index), |ui| {
                ui.separator();
                let title = lang.t(desc.title);
                ui.strong(format!(
                    "{} · {}",
                    scene.name,
                    crate::editing::layer_label(layer, &title)
                ));
                for field in fields {
                    if matches!(field.kind, Control::File) {
                        changed |= image_field(ui, lang, layer);
                    } else if let Some(value) = ui
                        .push_id(field.key, |ui| {
                            inspector::setting(
                                ui,
                                lang,
                                field,
                                &layer.settings[field.key],
                                &desc.defaults[field.key],
                            )
                        })
                        .inner
                    {
                        if matches!(
                            (desc.id, field.key),
                            ("lamp", "color") | ("social", "accent")
                        ) {
                            layer.settings["custom"] = true.into();
                        }
                        layer.settings[field.key] = value;
                        changed = true;
                    }
                }
            });
        }
    }
    changed
}

impl Editor {
    pub(crate) fn templates_menu(&mut self, ui: &mut Ui, library: bool) {
        ui.menu_button(self.lang.t("scene-templates"), |ui| {
            ui.set_width(ui.ctx().content_rect().width().min(250.));
            if let Some(id) = self.scene_id().map(String::from) {
                let mut marked = self.doc.scene_library.templates.contains(&id);
                let label = format!(
                    "{} · {}",
                    self.lang.t("scene-template-mark"),
                    self.doc.scenes[&id].name
                );
                if ui.checkbox(&mut marked, label).changed() {
                    self.mark_template(id, marked);
                }
                ui.separator();
            }
            if self.doc.scene_library.templates.is_empty() {
                if self.scene_id().is_none() {
                    ui.weak(self.lang.t("scene-template-empty"));
                }
                return;
            }
            let mut choice = None;
            let query = if self.doc.scene_library.templates.len() > 6 {
                let id = ui.make_persistent_id("template-query");
                let mut value = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
                ui.add(
                    egui::TextEdit::singleline(&mut value)
                        .desired_width(f32::INFINITY)
                        .hint_text(self.lang.t("schedule-search")),
                );
                let query = value.trim().to_lowercase();
                ui.data_mut(|d| d.insert_temp(id, value));
                query
            } else {
                String::new()
            };
            let mut matched = false;
            egui::ScrollArea::vertical()
                .max_height(280.)
                .show(ui, |ui| {
                    for id in self
                        .doc
                        .scene_ids()
                        .into_iter()
                        .filter(|id| self.doc.scene_library.templates.contains(*id))
                    {
                        let name = self.doc.scenes[id].name.trim();
                        let label = if name.is_empty() { id } else { name };
                        if !query.is_empty() && !label.to_lowercase().contains(&query) {
                            continue;
                        }
                        matched = true;
                        if ui
                            .add(egui::Button::new(label).truncate())
                            .on_hover_text(label)
                            .clicked()
                        {
                            choice = Some(id.to_owned());
                            ui.close();
                        }
                    }
                });
            if !matched {
                ui.weak(self.lang.t("library-empty"));
            }
            if let Some(id) = choice {
                self.start_template(&id, library);
            }
        });
    }

    pub(crate) fn mark_template(&mut self, id: String, marked: bool) {
        if marked {
            self.doc.scene_library.templates.insert(id);
        } else {
            self.doc.scene_library.templates.remove(&id);
        }
    }

    pub(crate) fn start_template(&mut self, id: &str, library: bool) {
        match Template::new(&self.doc, id, library, self.settings.defaults.cue_ms) {
            Ok(draft) => self.edit_dialog(Dialog::Template(Box::new(draft))),
            Err(error) => self.message = format!("{error:#}"),
        }
    }

    pub(crate) fn template_dialog(&mut self, ui: &mut Ui, draft: &mut Template) -> bool {
        let t = |key| self.lang.t(key);
        let screen = ui.ctx().content_rect().size();
        ui.set_width((screen.x - 56.).clamp(240., 420.));
        ui.heading(t("scene-template-create"));
        ui.scope(|ui| draft.preview.show(ui, &draft.draft, &draft.id));
        ui.label(t("scene-name"));
        let name = ui.add(
            egui::TextEdit::singleline(&mut draft.name)
                .desired_width(f32::INFINITY)
                .char_limit(128)
                .hint_text(t("scene-name")),
        );
        if name.changed() {
            draft.error.clear();
        }
        if self.focus_filter {
            name.request_focus();
            self.focus_filter = false;
        }
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut draft.append, t("scene-add-to-playlist"));
            if draft.append {
                egui::ComboBox::from_id_salt("template-playlist")
                    .width(164.)
                    .truncate()
                    .selected_text(&draft.playlist)
                    .show_ui(ui, |ui| {
                        for name in self.doc.playlists.keys() {
                            if ui
                                .add(
                                    egui::Button::selectable(&draft.playlist == name, name)
                                        .truncate(),
                                )
                                .on_hover_text(name)
                                .clicked()
                            {
                                draft.playlist.clone_from(name);
                                draft.error.clear();
                            }
                        }
                    })
                    .response
                    .on_hover_text(&draft.playlist);
                ui.add(
                    egui::DragValue::new(&mut draft.duration_ms)
                        .speed(50)
                        .range(100..=3_600_000)
                        .suffix(" ms"),
                )
                .on_hover_text(t("duration"));
            }
        });
        ui.weak(t("scene-template-hint"));
        let changed = egui::ScrollArea::vertical()
            .id_salt(("template", &draft.id))
            .max_height((screen.y - 420.).clamp(70., 340.))
            .show(ui, |ui| {
                fields(ui, &self.lang, &self.registry, &mut draft.draft)
            })
            .inner;
        if changed {
            draft.preview.changed();
            draft.error.clear();
            ui.ctx().request_repaint();
        }
        let name_valid = !draft.name.trim().is_empty()
            && !self
                .doc
                .scenes
                .values()
                .any(|s| s.name.trim() == draft.name.trim());
        if !name_valid {
            ui.weak(t("styles-unique"));
        }
        ui.separator();
        let (create, cancel) = ui
            .horizontal_wrapped(|ui| {
                let create = ui
                    .add_enabled(
                        name_valid && draft.preview.ready(),
                        egui::Button::new(t("add-scene")),
                    )
                    .clicked();
                (create, ui.button(t("cancel")).clicked())
            })
            .inner;
        if cancel {
            return true;
        }
        if create {
            match draft.create(&self.doc) {
                Ok((doc, id)) => {
                    self.doc = doc;
                    if draft.append {
                        self.focus = Some(crate::Tab::Playlist);
                        self.select(self.doc.playlist().items.len() - 1);
                    } else {
                        self.focus = Some(crate::Tab::Scenes);
                        self.select_library(id);
                    }
                    self.message.clear();
                    return true;
                }
                Err(error) => draft.error = format!("{error:#}"),
            }
        }
        if !draft.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &draft.error);
        }
        false
    }
}
