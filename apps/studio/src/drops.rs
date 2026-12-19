use crate::{Editor, I18n, Tab, video::Target};
use eframe::egui::{self, Context, LayerId, Pos2, Rect, Ui};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const IMAGES: &[&str] = &["jpg", "jpeg", "png", "apng", "gif", "bmp", "webp"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DropMode {
    #[default]
    Auto,
    Scene,
    Layer,
    Ask,
}

impl DropMode {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Scene, Self::Layer, Self::Ask];

    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "drop-auto",
            Self::Scene => "drop-scene",
            Self::Layer => "drop-layer",
            Self::Ask => "drop-ask",
        }
    }

    pub fn picker(&mut self, ui: &mut Ui, lang: &I18n) -> egui::Response {
        let previous = *self;
        let mut response = egui::ComboBox::from_id_salt("media-drop")
            .selected_text(lang.t(self.key()))
            .width(165.)
            .show_ui(ui, |ui| {
                for mode in Self::ALL {
                    ui.selectable_value(self, mode, lang.t(mode.key()));
                }
            })
            .response;
        if *self != previous {
            response.mark_changed();
        }
        response
    }

    fn target(self, tab: Option<Tab>, scene: Option<&str>, playlist: &str) -> Option<Target> {
        match (self, tab) {
            (Self::Ask, _) => None,
            (Self::Layer, _) | (Self::Auto, Some(Tab::Stage | Tab::Layers)) => {
                scene.map(|id| Target::Layer(id.to_owned()))
            }
            (_, Some(Tab::Playlist | Tab::Timeline)) => Some(Target::Playlist(playlist.to_owned())),
            (Self::Scene, _) | (Self::Auto, Some(Tab::Scenes)) => Some(Target::Library),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct MediaDrops {
    pointer: Option<(Pos2, LayerId)>,
    tab: Option<Tab>,
    prompt: Vec<PathBuf>,
}

impl MediaDrops {
    pub fn begin(&mut self, ctx: &Context) {
        self.tab = None;
        self.pointer = None;
        if ctx.input(|i| !i.raw.dropped_files.is_empty())
            && let Some(pos) = drop_position(ctx)
            && let Some(layer) = ctx.layer_id_at(pos)
        {
            self.pointer = Some((pos, layer));
        }
    }

    pub fn hit(&mut self, tab: Tab, layer: LayerId, rect: Rect) {
        if let Some((pos, top)) = self.pointer
            && top == layer
            && rect.contains(pos)
        {
            self.tab = Some(tab);
        }
    }
}

#[cfg(windows)]
fn drop_position(ctx: &Context) -> Option<Pos2> {
    // Windows file drops bypass normal pointer motion events in winit.
    let pixels = pixel_drop_position::cursor_pixels()?;
    let origin = ctx.input(|i| i.viewport().inner_rect)?.min;
    Some(viewport_position(pixels, origin, ctx.pixels_per_point()))
}

#[cfg(any(windows, test))]
fn viewport_position((x, y): (i32, i32), origin: Pos2, scale: f32) -> Pos2 {
    egui::pos2(x as f32, y as f32) / scale - origin.to_vec2()
}

#[cfg(not(windows))]
fn drop_position(ctx: &Context) -> Option<Pos2> {
    ctx.pointer_hover_pos()
}

fn media_paths(files: Vec<egui::DroppedFile>) -> Option<Vec<PathBuf>> {
    files
        .into_iter()
        .map(|file| {
            let path = file.path?;
            let ext = path.extension()?.to_str()?;
            let image = IMAGES.iter().any(|kind| ext.eq_ignore_ascii_case(kind));
            ((image || crate::video::is_video(&path)) && path.to_str().is_some() && path.is_file())
                .then_some(path)
        })
        .collect()
}

impl Editor {
    pub fn media_drops(&mut self, ui: &mut Ui) {
        if self.pending.is_some() || self.closing {
            self.drops.prompt.clear();
            return;
        }
        let files = ui.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
        if !files.is_empty() {
            if self.video.busy() {
                self.message = self.lang.t("video-busy");
            } else if !self.drops.prompt.is_empty() || ui.memory(|m| m.top_modal_layer().is_some())
            {
                self.message = self.lang.t("drop-busy");
            } else if let Some(paths) = media_paths(files) {
                let mode = self.settings.defaults.media_drop;
                if let Some(target) =
                    mode.target(self.drops.tab, self.scene_id(), &self.doc.selected)
                {
                    self.import_media(paths, target);
                } else {
                    self.drops.prompt = paths;
                }
            } else {
                self.message = self.lang.t("drop-unsupported");
            }
        }
        if !self.drops.prompt.is_empty() {
            self.drop_dialog(ui.ctx());
        }
    }

    fn drop_dialog(&mut self, ctx: &Context) {
        let scene = self.scene_id();
        let mut choice = None;
        let modal = egui::Modal::new("media-drop".into()).show(ctx, |ui| {
            ui.set_width(360.);
            ui.heading(self.lang.t("drop-title"));
            let files = &self.drops.prompt;
            ui.weak(format!("{} ({})", self.lang.t("drop-files"), files.len()));
            if files.iter().any(|path| crate::video::is_video(path)) {
                ui.weak(self.lang.t("video-hint"));
            }
            ui.separator();
            if ui.button(self.lang.t("drop-library")).clicked() {
                choice = Some(Target::Library);
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button(self.lang.t("drop-playlist")).clicked() {
                    choice = Some(Target::Playlist(self.doc.selected.clone()));
                }
                ui.label(&self.doc.selected);
            });
            ui.horizontal_wrapped(|ui| {
                let button = egui::Button::new(self.lang.t("drop-layers"));
                if ui.add_enabled(scene.is_some(), button).clicked() {
                    choice = scene.map(|id| Target::Layer(id.to_owned()));
                }
                if let Some(id) = scene {
                    ui.label(&self.doc.scenes[id].name);
                } else {
                    ui.weak(self.lang.t("drop-no-scene"));
                }
            });
            ui.separator();
            if ui.button(self.lang.t("cancel")).clicked() {
                ui.close();
            }
        });
        if modal.should_close() {
            self.drops.prompt.clear();
        } else if let Some(target) = choice {
            let paths = std::mem::take(&mut self.drops.prompt);
            self.import_media(paths, target);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{DroppedFile, pos2};

    #[test]
    fn auto_follows_the_drop_panel_and_requires_an_actual_scene_for_layers() {
        let auto = |tab, id| DropMode::Auto.target(Some(tab), id, "Second");
        for tab in [Tab::Stage, Tab::Layers] {
            assert_eq!(auto(tab, Some("tree")), Some(Target::Layer("tree".into())));
            assert_eq!(auto(tab, None), None);
        }
        assert_eq!(auto(Tab::Scenes, None), Some(Target::Library));
        for tab in [Tab::Playlist, Tab::Timeline] {
            assert_eq!(
                auto(tab, Some("tree")),
                Some(Target::Playlist("Second".into()))
            );
        }
        for tab in [
            Tab::Outputs,
            Tab::Inspector,
            Tab::Football,
            Tab::Stream,
            Tab::Widgets,
        ] {
            assert_eq!(auto(tab, Some("tree")), None);
        }
        assert_eq!(DropMode::Auto.target(None, Some("tree"), "Second"), None);
    }

    #[test]
    fn overrides_apply_even_outside_the_dock_and_never_invent_a_layer_target() {
        for tab in [
            None,
            Some(Tab::Stage),
            Some(Tab::Timeline),
            Some(Tab::Scenes),
        ] {
            let target = |mode: DropMode| mode.target(tab, Some("tree"), "Lights");
            assert_eq!(target(DropMode::Ask), None);
            assert_eq!(target(DropMode::Layer), Some(Target::Layer("tree".into())));
            assert_eq!(DropMode::Layer.target(tab, None, "Lights"), None);
            let expected = if tab == Some(Tab::Timeline) {
                Target::Playlist("Lights".into())
            } else {
                Target::Library
            };
            assert_eq!(target(DropMode::Scene), Some(expected));
        }
    }

    #[test]
    fn hit_testing_accounts_for_zoom_negative_screen_coordinates_and_floating_windows() {
        let pos = viewport_position((-900, 525), pos2(-800., 100.), 1.5);
        assert_eq!(pos, pos2(200., 250.));
        let front = LayerId::new(egui::Order::Middle, egui::Id::new("floating"));
        let mut drops = MediaDrops {
            pointer: Some((pos, front)),
            ..Default::default()
        };
        let full = Rect::from_min_max(pos2(0., 0.), pos2(600., 400.));
        drops.hit(Tab::Stage, LayerId::background(), full);
        drops.hit(
            Tab::Timeline,
            front,
            Rect::from_min_max(pos2(0., 280.), full.max),
        );
        assert_eq!(drops.tab, None);
        drops.hit(Tab::Layers, front, full);
        assert_eq!(drops.tab, Some(Tab::Layers));
        drops.begin(&Context::default());
        assert_eq!(drops.tab, None);
    }

    #[test]
    fn mixed_drops_preserve_order_and_reject_incomplete_batches() {
        let dir = std::env::temp_dir().join(format!("fay-media-drop-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let paths = ["first.GiF", "two.MOV", "third.webp"].map(|name| dir.join(name));
        for path in &paths {
            std::fs::write(path, []).unwrap();
        }
        let file = |path| DroppedFile {
            path: Some(path),
            ..Default::default()
        };
        let files = paths.clone().map(file).to_vec();
        assert_eq!(media_paths(files.clone()).unwrap(), paths);
        for invalid in [
            DroppedFile::default(),
            file(dir.join("missing.png")),
            file(dir.join("notes.txt")),
        ] {
            let mut batch = files.clone();
            batch.push(invalid);
            assert!(media_paths(batch).is_none());
        }
        for path in paths {
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }
}
