use crate::{Editor, Tab, artwork::Action, i18n::I18n, video::Target};
use eframe::egui::{self, Ui};
use pixel_core::Layer;
use pixel_timeline::Playlist;

pub enum Dialog {
    Playlist(Option<String>),
    DeletePlaylist(String, Playlist),
    Source(String),
    Rename(String, usize, Layer),
    RenameScene(String, String),
    Delete(String, usize, Layer),
    DeleteScene(String, pixel_core::Scene),
}

pub fn layer_label<'a>(layer: &'a Layer, default: &'a str) -> &'a str {
    match layer.name.trim() {
        "" => default,
        name => name,
    }
}

pub fn center_square(layer: &mut Layer, (w, h): (u32, u32)) {
    let d = w.min(h);
    layer.size = Some((d, d));
    layer.origin = [((w - d) / 2) as i32, ((h - d) / 2) as i32];
}

fn category(id: &str) -> &'static str {
    match id {
        "text" | "media" | "solid" | "lamp" | "pixel-art" => "add-basic",
        "matrix" | "rainbow" | "fire" | "pulse" | "heart" | "alarm" | "goal" => "add-effects",
        _ if id.starts_with("panel-") => "add-native",
        _ => "add-live",
    }
}

pub fn layer_menu(ui: &mut Ui, lang: &I18n, layer: &mut Layer, size: (u32, u32)) -> Option<Action> {
    let mut op = None;
    if ui
        .button(lang.t(if layer.locked {
            "inspector-unlock"
        } else {
            "inspector-lock"
        }))
        .clicked()
    {
        layer.locked = !layer.locked;
        ui.close();
    }
    if ui
        .add_enabled(!layer.locked, egui::Button::new(lang.t("inspector-center")))
        .clicked()
    {
        let (w, h) = layer.size.unwrap_or(size);
        layer.origin = [
            (size.0 as i32 - w as i32) / 2,
            (size.1 as i32 - h as i32) / 2,
        ];
        ui.close();
    }
    if ui.button(lang.t("duplicate")).clicked() {
        op = Some(Action::Copy);
    }
    if ui
        .add_enabled(
            !layer.locked,
            egui::Button::new(lang.t("remove")).shortcut_text("Del"),
        )
        .clicked()
    {
        op = Some(Action::Remove);
    }
    if op.is_some() {
        ui.close();
    }
    op
}

impl Editor {
    pub fn edit_dialog(&mut self, dialog: Dialog) {
        self.filter.clear();
        if let Dialog::Rename(_, _, layer) = &dialog {
            self.filter.clone_from(&layer.name);
        }
        if let Dialog::RenameScene(_, name) = &dialog {
            self.filter.clone_from(name);
        }
        self.dialog = Some(dialog);
        self.focus_filter = true;
    }

    pub fn apply_layer(&mut self, id: &str, i: usize, op: Action) {
        let Some(scene) = self.doc.scenes.get_mut(id) else {
            return;
        };
        let layers = &mut scene.layers;
        if i >= layers.len() {
            return;
        }
        match op {
            Action::Up if i + 1 < layers.len() => {
                layers.swap(i, i + 1);
                self.layer = i + 1;
            }
            Action::Down if i > 0 => {
                layers.swap(i, i - 1);
                self.layer = i - 1;
            }
            Action::Copy => {
                layers.insert(i + 1, layers[i].clone());
                self.layer = i + 1;
            }
            Action::Remove if !layers[i].locked => {
                let dialog = Dialog::Delete(id.into(), i, layers[i].clone());
                self.edit_dialog(dialog);
            }
            _ => return,
        }
        self.output = false;
    }

    fn source_picker(&mut self, ui: &mut Ui) -> Option<&'static str> {
        let mut picked = None;
        let mut first = None;
        ui.heading(self.lang.t("add-layer"));
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .hint_text(self.lang.t("add-filter"))
                .desired_width(f32::INFINITY),
        );
        if self.focus_filter {
            field.request_focus();
            self.focus_filter = false;
        }
        let needle = self.filter.trim().to_lowercase();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .max_height(380.)
            .show(ui, |ui| {
                for group in ["add-basic", "add-live", "add-effects", "add-native"] {
                    let mut header = false;
                    for d in self.registry.iter() {
                        if matches!(d.id, "panel-rhythm" | "panel-rhythm-frame")
                            || category(d.id) != group
                            || (matches!(
                                d.id,
                                crate::football::score::ID | crate::football::prematch::ID
                            ) && !self.live_match.options.enabled)
                        {
                            continue;
                        }
                        let name = self.lang.t(if d.id == "media" {
                            "add-media-video"
                        } else {
                            d.title
                        });
                        if !name.to_lowercase().contains(&needle)
                            && !(d.id == "solid"
                                && d.fields.iter().any(|field| match field.kind {
                                    pixel_core::Control::Choice(items) => {
                                        items.iter().any(|(_, key)| {
                                            self.lang.t(key).to_lowercase().contains(&needle)
                                        })
                                    }
                                    _ => false,
                                }))
                            && !d.id.contains(&needle)
                            && !self.lang.t(group).to_lowercase().contains(&needle)
                        {
                            continue;
                        }
                        if !header {
                            ui.separator();
                            ui.strong(self.lang.t(group));
                            header = true;
                        }
                        first.get_or_insert(d.id);
                        if ui
                            .add_sized(
                                [ui.available_width(), 23.],
                                egui::Button::new("").left_text(name),
                            )
                            .clicked()
                        {
                            picked = Some(d.id);
                        }
                    }
                }
                if first.is_none() {
                    ui.weak(self.lang.t("empty"));
                }
            });
        if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            return first;
        }
        picked
    }

    fn add_source(&mut self, id: &str, kind: &str) {
        if kind == "pixel-art" {
            self.open_pixels(id, None);
            return;
        }
        if kind == "media" {
            if let Some(path) = self.media_dialog().pick_file() {
                self.import_media(vec![path], Target::Layer(id.into()));
            }
            return;
        }
        let size = self.doc.wall().map(|w| w.size()).unwrap_or((64, 16));
        if let Some(layer) = self.source_layer(kind, size, self.lang.locale()) {
            self.insert_layer(id, layer);
        }
    }

    pub(crate) fn source_layer(&self, kind: &str, size: (u32, u32), locale: &str) -> Option<Layer> {
        let d = self.registry.get(kind)?;
        let mut layer = if kind == crate::audio::ID {
            self.audio.layer()
        } else {
            Layer::new(d.id, self.settings.defaults.layer_settings(d))
        };
        if matches!(kind, "heart" | "pulse" | "fire") {
            layer.settings["transparent"] = true.into();
        }
        if matches!(kind, "date" | "clock") {
            layer.settings["language"] = locale.into();
        }
        if matches!(kind, "heart" | "pulse") {
            center_square(&mut layer, size);
        }
        Some(layer)
    }

    fn insert_layer(&mut self, id: &str, layer: Layer) {
        if let Some(scene) = self.doc.scenes.get_mut(id) {
            let index = scene.layers.len();
            scene.layers.push(layer);
            if self.scene_id() == Some(id) {
                self.layer = index;
                self.output = false;
                self.focus = Some(Tab::Inspector);
            }
        }
    }

    pub fn editing_dialog(&mut self, ui: &mut Ui) {
        if self.dialog.is_none()
            && !self.output
            && !self.drawing_shortcuts()
            && self.pending.is_none()
            && !egui::Popup::is_any_open(ui.ctx())
            && ui.memory(|m| m.focused().is_none() && m.top_modal_layer().is_none())
            && ui.input(|i| i.key_pressed(egui::Key::Delete))
            && let Some(id) = self.scene_id().map(String::from)
        {
            self.apply_layer(&id, self.layer, Action::Remove);
        }
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        let mut close = false;
        let mut source = None;
        let modal = egui::Modal::new("editor-dialog".into()).show(ui.ctx(), |ui| {
            ui.set_width(310.);
            match &dialog {
                Dialog::Playlist(scene) => {
                    ui.heading(self.lang.t("add-list"));
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.filter)
                            .desired_width(f32::INFINITY)
                            .hint_text(self.lang.t("list-name")),
                    );
                    if self.focus_filter {
                        field.request_focus();
                        self.focus_filter = false;
                    }
                    let name = self.filter.trim().to_owned();
                    let valid = !name.is_empty() && !self.doc.playlists.contains_key(&name);
                    if !name.is_empty() && !valid {
                        ui.weak(self.lang.t("list-exists"));
                    }
                    if ui
                        .add_enabled(valid, egui::Button::new(self.lang.t("add-list")))
                        .clicked()
                        || (valid
                            && field.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    {
                        self.doc.playlists.insert(name.clone(), Playlist::default());
                        if let Some(id) = scene {
                            self.append_to(id, name);
                        } else {
                            self.doc.selected = name;
                            self.select(0);
                            self.focus = Some(Tab::Playlist);
                        }
                        close = true;
                    }
                }
                Dialog::Source(_) => source = self.source_picker(ui),
                Dialog::RenameScene(id, original) => {
                    ui.heading(self.lang.t("scene-rename"));
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.filter)
                            .desired_width(f32::INFINITY)
                            .char_limit(128),
                    );
                    if self.focus_filter {
                        field.request_focus();
                        self.focus_filter = false;
                    }
                    let name = self.filter.trim();
                    let valid = !name.is_empty();
                    if ui
                        .add_enabled(valid, egui::Button::new(self.lang.t("scene-rename")))
                        .clicked()
                        || (valid
                            && field.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    {
                        if let Some(scene) = self.doc.scenes.get_mut(id)
                            && scene.name == *original
                        {
                            scene.name = name.to_owned();
                        }
                        close = true;
                    }
                }
                Dialog::Rename(id, index, expected) => {
                    ui.heading(self.lang.t("layer-rename"));
                    let title = self
                        .registry
                        .get(&expected.kind)
                        .map_or_else(|| expected.kind.clone(), |d| self.lang.t(d.title));
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.filter)
                            .desired_width(f32::INFINITY)
                            .hint_text(title),
                    );
                    if self.focus_filter {
                        field.request_focus();
                        self.focus_filter = false;
                    }
                    ui.weak(self.lang.t("layer-name-hint"));
                    if ui.button(self.lang.t("layer-rename")).clicked()
                        || (field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    {
                        if let Some(layer) = self
                            .doc
                            .scenes
                            .get_mut(id)
                            .and_then(|s| s.layers.get_mut(*index))
                            && layer == expected
                            && !layer.locked
                        {
                            layer.name = self.filter.trim().into();
                        }
                        close = true;
                    }
                }
                Dialog::DeletePlaylist(name, expected) => {
                    close = self.confirm_playlist_deletion(ui, name, expected)
                }
                Dialog::DeleteScene(id, expected) => {
                    close = self.confirm_scene_deletion(ui, id, expected)
                }
                Dialog::Delete(id, index, expected) => {
                    ui.heading(self.lang.t("layer-delete"));
                    let title = self
                        .registry
                        .get(&expected.kind)
                        .map_or_else(|| expected.kind.clone(), |d| self.lang.t(d.title));
                    ui.label(layer_label(expected, &title));
                    if ui.button(self.lang.t("remove")).clicked() {
                        if let Some(scene) = self.doc.scenes.get_mut(id)
                            && scene.layers.get(*index) == Some(expected)
                            && !expected.locked
                        {
                            scene.layers.remove(*index);
                            self.layer = (*index).min(scene.layers.len().saturating_sub(1));
                        }
                        close = true;
                    }
                }
            }
            close |= ui.button(self.lang.t("cancel")).clicked();
        });
        if let (Dialog::Source(id), Some(kind)) = (&dialog, source) {
            self.add_source(id, kind);
        } else if !close && !modal.should_close() {
            self.dialog = Some(dialog);
        }
    }

    pub fn media_dialog(&self) -> rfd::FileDialog {
        rfd::FileDialog::new()
            .add_filter(self.lang.t("images"), crate::drops::IMAGES)
            .add_filter(self.lang.t("video-files"), crate::video::VIDEOS)
    }

    fn finish_media(&mut self, target: Target, imports: Vec<crate::video::Imported>) {
        for item in imports {
            match &target {
                Target::Replace(id, index, _) => {
                    if let Some(layer) = self
                        .doc
                        .scenes
                        .get_mut(id)
                        .and_then(|s| s.layers.get_mut(*index))
                    {
                        item.replace_file(layer);
                        self.output = false;
                    }
                }
                Target::Library => self.insert_media(item.into_scene()),
                Target::Intro(target) => self.stream.install_intro(target, item.into_scene()),
                Target::GoalIntro(target) => self
                    .live_match
                    .options
                    .install_intro(target, item.into_scene()),
                Target::Playlist(name) => {
                    if *name != self.doc.selected {
                        self.doc.selected.clone_from(name);
                        self.focus = Some(Tab::Playlist);
                    }
                    let duration = item.cue_ms(self.settings.defaults.cue_ms);
                    self.add_media(item.into_scene(), duration);
                }
                Target::Layer(id) => {
                    let mut scene = item.into_scene();
                    if let Some(layer) = scene.layers.pop() {
                        self.insert_layer(id, layer);
                    }
                }
            }
        }
    }

    pub fn poll_video(&mut self, ui: &mut Ui) {
        match self.video.options_ui(ui, &self.lang) {
            Ok(true) => return,
            Err(error) => {
                self.message = format!("{}  {error:#}", self.lang.t("media-failed"));
                return;
            }
            Ok(false) => {}
        }
        let default = self.settings.defaults.cue_ms;
        if let Some(result) = self.video.poll(|target, imports| {
            let valid = match target {
                Target::Intro(target) => imports.len() == 1 && self.stream.accepts_intro(target),
                Target::GoalIntro(target) => {
                    imports.len() == 1 && self.live_match.options.accepts_intro(target)
                }
                Target::Playlist(name) => fits_playlist(
                    &self.doc,
                    name,
                    imports.iter().map(|item| item.cue_ms(default)),
                ),
                _ => fits_destination(&self.doc, target, imports.len(), default),
            };
            anyhow::ensure!(valid, self.lang.t("drop-limit"));
            Ok(())
        }) {
            match result {
                Ok((target, paths)) => self.finish_media(target, paths),
                Err(e) => self.message = format!("{}  {e:#}", self.lang.t("media-failed")),
            }
        }
        if self.video.busy() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
            egui::Modal::new("video-import".into()).show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(self.lang.t("media-loading"));
                });
                if ui.button(self.lang.t("cancel")).clicked() {
                    self.video.cancel();
                }
            });
        }
    }
}

pub(crate) fn fits_destination(
    doc: &pixel_show::Project,
    target: &Target,
    count: usize,
    duration_ms: u64,
) -> bool {
    match target {
        Target::Replace(id, index, previous) => {
            count == 1
                && doc
                    .scenes
                    .get(id)
                    .and_then(|scene| scene.layers.get(*index))
                    .is_some_and(|layer| {
                        layer.kind == "media"
                            && !layer.locked
                            && (layer.settings.is_object() || layer.settings.is_null())
                            && layer == previous.as_ref()
                    })
        }
        Target::Library => true,
        Target::Intro(_) | Target::GoalIntro(_) => count == 1,
        Target::Layer(id) => doc.scenes.get(id).is_some_and(|scene| {
            scene.layers.len().saturating_add(count) <= pixel_core::Scene::MAX_LAYERS
        }),
        Target::Playlist(name) => fits_playlist(doc, name, std::iter::repeat_n(duration_ms, count)),
    }
}

fn fits_playlist(
    doc: &pixel_show::Project,
    name: &str,
    durations: impl Iterator<Item = u64>,
) -> bool {
    let mut lists = doc.playlists.clone();
    let Some(list) = lists.get_mut(name) else {
        return false;
    };
    list.items
        .extend(durations.map(|duration_ms| pixel_timeline::Cue {
            target: pixel_timeline::Target::Scene(format!("scene-{}", usize::MAX)),
            duration_ms,
        }));
    lists
        .keys()
        .all(|key| pixel_timeline::compile(&lists, key).is_ok())
}

#[test]
fn import_checks_the_whole_batch_including_parent_playlists() {
    let mut doc = pixel_show::Project::default();
    let id = doc.insert_scene(pixel_show::Project::media_scene(std::path::Path::new(
        "one.png",
    )));
    let replace = Target::Replace(id.clone(), 0, Box::new(doc.scenes[&id].layers[0].clone()));
    assert!(fits_destination(&doc, &replace, 1, 100));
    assert!(!fits_destination(&doc, &replace, 2, 100));
    doc.scenes.get_mut(&id).unwrap().layers[0].settings["path"] = "changed.png".into();
    assert!(!fits_destination(&doc, &replace, 1, 100));
    doc.scenes.get_mut(&id).unwrap().layers[0].settings = false.into();
    let invalid = Target::Replace(id.clone(), 0, Box::new(doc.scenes[&id].layers[0].clone()));
    assert!(!fits_destination(&doc, &invalid, 1, 100));
    let layers = Target::Layer(id);
    assert!(fits_destination(&doc, &layers, 127, 100));
    assert!(!fits_destination(&doc, &layers, 128, 100));
    doc.playlists.insert("child".into(), Default::default());
    doc.playlist_mut().looped = true;
    doc.playlist_mut().items.push(pixel_timeline::Cue {
        target: pixel_timeline::Target::Playlist("child".into()),
        duration_ms: 600_000,
    });
    let playlist = Target::Playlist("child".into());
    assert!(fits_destination(&doc, &playlist, 1, 8000));
    assert!(!fits_destination(&doc, &playlist, 1, 100));
}

#[test]
fn layer_names_override_localized_titles_until_cleared() {
    let mut layer = Layer::default();
    assert_eq!(layer_label(&layer, "Text"), "Text");
    layer.name = "  Countdown ".into();
    assert_eq!(layer_label(&layer, "Tekst"), "Countdown");
    layer.name = " ".into();
    assert_eq!(layer_label(&layer, "Tekst"), "Tekst");
}

#[test]
fn square_effects_fit_horizontal_vertical_and_square_panels() {
    let mut layer = Layer::new("pulse", serde_json::json!({}));
    for (stage, origin, side) in [
        ((64, 16), [24, 0], 16),
        ((16, 64), [0, 24], 16),
        ((32, 32), [0, 0], 32),
    ] {
        center_square(&mut layer, stage);
        assert_eq!(layer.origin, origin);
        assert_eq!(layer.size, Some((side, side)));
    }
}
