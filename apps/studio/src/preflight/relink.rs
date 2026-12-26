use super::{Editor, I18n, Preflight};
use crate::{Project, video::Target};
use eframe::egui::Ui;
use pixel_core::Layer;
use std::path::Path;

impl Preflight {
    pub(crate) fn has_results(&self) -> bool {
        self.result.is_some()
    }
}

#[derive(Clone)]
pub(super) struct Link {
    scene: String,
    index: usize,
    expected: Box<Layer>,
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Link")
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}

impl Link {
    pub(super) fn new(scene: &str, index: usize, layer: &Layer) -> Option<Self> {
        matches!(layer.kind.as_str(), "media" | "text").then(|| Self {
            scene: scene.to_owned(),
            index,
            expected: Box::new(layer.clone()),
        })
    }

    pub(super) fn button(&self, ui: &mut Ui, lang: &I18n) -> bool {
        let path = self.expected.settings["path"].as_str().unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            if let Some(name) = Path::new(path).file_name() {
                ui.monospace(super::checks::short(&name.to_string_lossy()));
            }
            if self.expected.locked {
                ui.weak(lang.t("inspector-locked"));
                false
            } else {
                ui.button(lang.t("relink-file")).clicked()
            }
        })
        .inner
    }

    fn current<'a>(&self, doc: &'a mut Project) -> Option<&'a mut Layer> {
        doc.scenes
            .get_mut(&self.scene)?
            .layers
            .get_mut(self.index)
            .filter(|layer| !layer.locked && **layer == *self.expected)
    }
}

impl Editor {
    pub(super) fn relink(&mut self, link: Link) {
        let Some(layer) = link.current(&mut self.doc) else {
            self.run_preflight();
            return;
        };
        if layer.kind == "text" {
            let Some(path) = rfd::FileDialog::new()
                .add_filter("UTF-8", &["txt"])
                .pick_file()
            else {
                return;
            };
            let Some(raw) = path
                .to_str()
                .filter(|s| pixel_sources::read_text_file(s).is_ok())
            else {
                self.message = self.lang.t("preflight-file");
                return;
            };
            layer.settings["path"] = raw.into();
            self.run_preflight();
        } else if let Some(path) = self.media_dialog().pick_file() {
            let target = Target::Replace(link.scene, link.index, link.expected);
            self.import_media(vec![path], target);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_original_unlocked_layer_can_be_relinked() {
        let mut doc = Project::default();
        let id = doc.add_scene(
            pixel_core::Scene {
                name: "Paint".into(),
                layers: vec![Layer::new(
                    "text",
                    json!({"input":"file","path":"missing.txt"}),
                )],
            },
            500,
        );
        let link = Link::new(&id, 0, &doc.scenes[&id].layers[0]).unwrap();
        link.current(&mut doc).unwrap().settings["path"] = "new.txt".into();
        assert!(link.current(&mut doc).is_none());
        let layer = &mut doc.scenes.get_mut(&id).unwrap().layers[0];
        layer.locked = true;
        let locked = Link::new(&id, 0, layer).unwrap();
        assert!(locked.current(&mut doc).is_none());
        doc.scenes.remove(&id);
        assert!(link.current(&mut doc).is_none());
    }
}
