use crate::{
    Editor, I18n,
    editing::fits_destination,
    video::{self, Target},
};
use eframe::egui::{self, Ui};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub(crate) fn is_intro(scene: &pixel_core::Scene) -> bool {
    let [layer] = scene.layers.as_slice() else {
        return false;
    };
    matches!(
        layer.kind.as_str(),
        "media" | crate::football::feed::ALERT_MEDIA
    )
}

pub(crate) fn set_intro_trim(scene: &mut pixel_core::Scene, trim: bool) {
    if is_intro(scene)
        && let Some(settings) = scene.layers[0].settings.as_object_mut()
    {
        if trim {
            settings.insert("trim_intro".into(), true.into());
        } else {
            settings.remove("trim_intro");
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Storage {
    #[default]
    Ask,
    Copy,
    Link,
}

impl Storage {
    fn key(self) -> &'static str {
        match self {
            Self::Ask => "drop-ask",
            Self::Copy => "media-copy",
            Self::Link => "media-link",
        }
    }

    pub fn picker(&mut self, ui: &mut Ui, lang: &I18n) -> egui::Response {
        let old = *self;
        let mut response = egui::ComboBox::from_id_salt("media-storage")
            .selected_text(lang.t(self.key()))
            .width(165.)
            .show_ui(ui, |ui| {
                for mode in [Self::Ask, Self::Copy, Self::Link] {
                    ui.selectable_value(self, mode, lang.t(mode.key()));
                }
            })
            .response;
        if old != *self {
            response.mark_changed();
        }
        response
    }
}

pub struct Prompt {
    paths: Vec<PathBuf>,
    target: Target,
}

pub struct Replacement {
    pub path: PathBuf,
    pub choice: Option<Storage>,
}

pub fn file_picker(ui: &mut Ui, lang: &I18n, settings: &serde_json::Value) -> Option<Replacement> {
    let source = settings["path"].as_str().unwrap_or_default();
    let path = Path::new(source);
    let id = ui.id().with(("media-file", source));
    let managed = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || video::managed(path)));
    let mut request = None;
    ui.horizontal_wrapped(|ui| {
        ui.weak(lang.t(if source.is_empty() {
            "sources-file"
        } else if managed {
            "media-imported"
        } else {
            "media-linked"
        }));
        if ui.button(lang.t("inspector-browse")).clicked() {
            let mut dialog = rfd::FileDialog::new()
                .add_filter(lang.t("images"), crate::drops::IMAGES)
                .add_filter(lang.t("video-files"), video::VIDEOS);
            if let Some(dir) = path.parent().filter(|p| p.is_dir()) {
                dialog = dialog.set_directory(dir);
            }
            if let Some(path) = dialog.pick_file() {
                request = Some(Replacement { path, choice: None });
            }
        }
        if !managed && !source.is_empty() && ui.small_button(lang.t("media-copy")).clicked() {
            request = Some(Replacement {
                path: path.into(),
                choice: Some(Storage::Copy),
            });
        }
    });

    let mut draft = ui
        .data_mut(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| source.into());
    let edit = ui
        .add(
            egui::TextEdit::singleline(&mut draft)
                .id(id)
                .desired_width(f32::INFINITY)
                .hint_text(lang.t("inspector-path")),
        )
        .on_hover_text(source);
    if draft != source && request.is_none() {
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let cancel = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
        ui.horizontal(|ui| {
            let use_path = ui
                .add_enabled(!draft.is_empty(), egui::Button::new(lang.t("media-use")))
                .clicked();
            if !draft.is_empty() && (enter || use_path) {
                request = Some(Replacement {
                    path: draft.trim_matches('"').into(),
                    choice: None,
                });
            } else if !cancel && !ui.small_button(lang.t("cancel")).clicked() {
                ui.data_mut(|d| d.insert_temp(id, draft));
                return;
            }
            ui.data_mut(|d| d.remove::<String>(id));
        });
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    request
}

impl Editor {
    pub fn import_media(&mut self, paths: Vec<PathBuf>, target: Target) {
        self.request_media(paths, target, None);
    }

    pub fn request_media(&mut self, paths: Vec<PathBuf>, target: Target, choice: Option<Storage>) {
        if self.video.busy() || self.media_prompt.is_some() {
            self.message = self.lang.t("video-busy");
            return;
        }
        let valid = match &target {
            Target::Playlist(name) if paths.iter().any(|path| video::is_video(path)) => {
                self.doc.playlists.contains_key(name)
            }
            _ => fits_destination(
                &self.doc,
                &target,
                paths.len(),
                self.settings.defaults.cue_ms,
            ),
        };
        if !valid {
            self.message = self.lang.t("drop-limit");
            return;
        }
        let mode = choice.unwrap_or(self.settings.defaults.media_storage);
        if mode == Storage::Ask
            && paths
                .iter()
                .any(|p| !video::is_video(p) && !video::managed(p))
        {
            self.media_prompt = Some(Prompt { paths, target });
            return;
        }
        let size = self.doc.wall().map(|w| w.size()).unwrap_or((64, 16));
        match self.video.start(paths, size, target, mode == Storage::Copy) {
            Ok(()) => self.message.clear(),
            Err(e) => self.message = format!("{}  {e:#}", self.lang.t("media-failed")),
        }
    }

    pub fn storage_prompt(&mut self, ui: &mut Ui) {
        let Some(prompt) = &self.media_prompt else {
            return;
        };
        let mut choice = None;
        let mut cancel = false;
        let modal = egui::Modal::new("media-storage".into()).show(ui.ctx(), |ui| {
            ui.set_width(390.);
            ui.heading(self.lang.t("media-question"));
            egui::ScrollArea::vertical().max_height(90.).show(ui, |ui| {
                for path in &prompt.paths {
                    ui.label(path.file_name().unwrap_or_default().to_string_lossy())
                        .on_hover_text(path.display().to_string());
                }
            });
            ui.separator();
            for (option, hint) in [
                (Storage::Copy, "media-copy-hint"),
                (Storage::Link, "media-link-hint"),
            ] {
                if ui.button(self.lang.t(option.key())).clicked() {
                    choice = Some(option);
                }
                ui.weak(self.lang.t(hint));
            }
            if prompt.paths.iter().any(|p| video::is_video(p)) {
                ui.weak(self.lang.t("video-hint"));
            }
            ui.separator();
            cancel = ui.button(self.lang.t("cancel")).clicked();
        });
        if let Some(choice) = choice {
            let pending = self.media_prompt.take().unwrap();
            self.request_media(pending.paths, pending.target, Some(choice));
        } else if cancel || modal.should_close() {
            self.media_prompt = None;
        }
    }
}
