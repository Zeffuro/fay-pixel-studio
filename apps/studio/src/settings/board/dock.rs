use super::{Editor, MODES, Scene, Tab, Ui, egui, variables::Values};
use crate::{INK, preview::led::Leds};
use pixel_core::{Canvas, PreparedScene};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(in crate::settings) struct Widgets {
    pub(super) values: Values,
    leds: Leds,
    preview: Option<(Scene, PreparedScene, Instant)>,
    canvas: Canvas,
    copied: Option<(String, Instant)>,
}

impl Editor {
    pub fn widgets_ui(&mut self, ui: &mut Ui) {
        let mut mode = self.settings.board.unwrap_or("clock");
        ui.horizontal_wrapped(|ui| {
            for id in MODES.into_iter().chain(["social"]) {
                if let Some(desc) = self.registry.get(id) {
                    crate::theme::tab_value(ui, &mut mode, id, self.lang.t(desc.title));
                }
            }
            crate::theme::tab_value(ui, &mut mode, "music", self.lang.t("music-title"));
        });
        self.settings.board = Some(mode);
        ui.separator();
        let form = |this: &mut Editor, ui: &mut Ui| {
            if matches!(mode, "social" | "weather") {
                ui.weak(this.lang.t("widget-shared"));
            }
            if mode == "music" {
                this.music_controls(ui);
            } else if mode == "social" {
                this.social_controls(ui);
            } else {
                this.widget_settings(ui, mode);
            }
        };
        if ui.available_width() >= 640. {
            ui.columns(2, |cols| {
                form(self, &mut cols[0]);
                self.widget_preview(&mut cols[1], mode);
            });
        } else {
            form(self, ui);
            ui.separator();
            self.widget_preview(ui, mode);
        }
    }

    fn widget_preview(&mut self, ui: &mut Ui, mode: &str) {
        let (mut scene, ready) = if mode == "music" {
            let Some(scene) = self.music_scene() else {
                return;
            };
            (scene, self.music.available())
        } else if mode == "social" {
            let Some(widget) = self.social_widget() else {
                return;
            };
            widget
        } else {
            let Some(scene) = self.board_scene(mode) else {
                return;
            };
            (scene, mode != "weather" || self.weather.available)
        };
        let layer = &mut scene.layers[0];
        let previous = layer.opacity;
        crate::inspector::opacity(ui, &self.lang, &mut layer.opacity);
        if previous != layer.opacity {
            let key = if mode == "social" {
                scene.name.as_str()
            } else {
                mode
            };
            self.settings
                .defaults
                .widget_opacity
                .insert(key.into(), layer.opacity);
            self.settings.mark_dirty();
        }
        let size = self
            .doc
            .wall()
            .ok()
            .map(|w| w.size())
            .filter(|(w, h)| w * h <= 16384)
            .unwrap_or((64, 16));
        let state = &mut self.settings.widgets;
        if state
            .preview
            .as_ref()
            .is_none_or(|(last, source, _)| last != &scene || source.size() != size)
        {
            state.preview = scene
                .prepare(&self.registry, size)
                .ok()
                .map(|source| (scene.clone(), source, Instant::now()));
        }
        ui.strong(self.lang.t("preview"));
        if let Some((_, source, start)) = &state.preview {
            source.render(start.elapsed().as_millis() as u64, &mut state.canvas);
            let dimensions = egui::vec2(size.0 as f32, size.1 as f32);
            let pitch =
                ((ui.available_width() - 12.).max(1.) / dimensions.x).min(175. / dimensions.y);
            let (rect, _) = ui.allocate_exact_size(
                dimensions * pitch + egui::Vec2::splat(12.),
                egui::Sense::hover(),
            );
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 4., INK);
            state.leds.spacing = self.preview.leds.spacing;
            state.leds.draw(
                &painter,
                rect.shrink(6.),
                size.0 as usize,
                &state.canvas.rgb,
            );
            ui.ctx()
                .request_repaint_after(Duration::from_millis(if mode == "alarm" {
                    50
                } else {
                    250
                }));
        }
        let active = self.held.matches_widget(&scene);
        let enabled = ready && state.preview.is_some() && !self.busy() && !self.snapshot.paused;
        if active && !self.settings.defaults.studio_mode {
            self.held.live_edits(ui, &self.lang);
            if enabled && !ui.input(|i| i.pointer.any_down()) {
                self.held.sync_widget(&scene);
            }
        }
        ui.horizontal_wrapped(|ui| {
            let label = if active {
                "scene-update"
            } else {
                self.scene_target()
            };
            if active && self.held.widget_current(&scene) {
                ui.colored_label(crate::theme::accent(ui), self.lang.t("live"));
            } else if ui
                .add_enabled(enabled, egui::Button::new(self.lang.t(label)))
                .clicked()
            {
                if mode == "music" {
                    self.present(crate::held::Request {
                        id: None,
                        scene: scene.clone(),
                    });
                } else if mode == "social" {
                    self.show_social(&scene.name);
                } else {
                    self.show_board(mode);
                }
                self.focus = Some(Tab::Widgets);
            }
            if active && ui.button(self.lang.t(self.held.release_key())).clicked() {
                self.held.stop();
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button(self.lang.t("audio-save-scene")).clicked() {
                self.insert_media(scene.clone());
                self.focus = Some(Tab::Scenes);
            }
            if ui.button(self.lang.t("scene-add-to-playlist")).clicked() {
                self.doc.add_scene(scene, self.settings.defaults.cue_ms);
                self.select(self.doc.playlist().items.len() - 1);
                self.focus = Some(Tab::Playlist);
            }
        });
        ui.separator();
        egui::CollapsingHeader::new(self.lang.t("widget-vars"))
            .default_open(true)
            .id_salt("widget-vars")
            .show(ui, |ui| {
                if matches!(mode, "lamp" | "alarm") {
                    ui.weak(self.lang.t("widget-vars-presets"));
                }
                let ns = if mode == "date" { "clock" } else { mode };
                for (provider, key, label) in self.registry.variables.fields() {
                    if provider != ns && provider != "widget" {
                        continue;
                    }
                    let token = crate::inspector::variable_token(provider, key);
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button(&token).clicked() {
                            ui.ctx().copy_text(token.clone());
                            self.settings.widgets.copied = Some((token.clone(), Instant::now()));
                        }
                        if self.settings.widgets.copied.as_ref().is_some_and(|(s, t)| {
                            s == &token && t.elapsed() < Duration::from_secs(2)
                        }) {
                            ui.label(self.lang.t("widget-copied"));
                        } else {
                            ui.weak(self.lang.t(label));
                        }
                    });
                }
            });
    }
}
