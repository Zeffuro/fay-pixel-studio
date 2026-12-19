mod capture;
mod device;
mod follow;
mod layer;
pub(crate) use layer::ID;

pub(crate) fn panel_rhythm(layer: &Layer) -> bool {
    match layer.kind.as_str() {
        ID => layer.settings["native"] == true,
        "panel-rhythm" | "panel-rhythm-frame" => layer.settings["native"] != false,
        _ => false,
    }
}

pub(crate) fn field_visible(values: &serde_json::Value, key: &str) -> bool {
    if values["native"].as_bool().unwrap_or(false) {
        return matches!(key, "native" | "style");
    }
    let palette = values["palette"].as_str().unwrap_or("gradient");
    match key {
        "style" => false,
        "color" => palette != "rainbow",
        "accent" => palette == "gradient",
        _ => true,
    }
}

pub(crate) fn uses_eq(scene: &Scene) -> bool {
    scene
        .layers
        .iter()
        .any(|layer| layer.visible && layer.opacity > 0 && layer.kind == ID)
}
mod output;
mod response;
mod spectrum;

use crate::{Editor, I18n, Tab, preview::led::Leds};
use capture::Capture;
use device::Input;
use eframe::egui::{self, Ui};
use layer::{Mode, Palette, Visual};
use pixel_core::{Layer, Registry, Scene};
use serde::{Deserialize, Serialize};
use spectrum::Frame;
use std::time::Duration;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Options {
    input: Input,
    follow: Option<bool>,
    gain: f32,
    auto: bool,
    smoothing: u32,
    visual: Visual,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            input: if cfg!(any(windows, target_os = "linux")) {
                Input::Playback
            } else {
                Input::Microphone
            },
            follow: None,
            gain: 1.8,
            auto: true,
            smoothing: 160,
            visual: Visual::default(),
        }
    }
}

#[derive(Default)]
pub(super) struct Audio {
    pub open: bool,
    pub options: Options,
    capture: Capture,
    follow: follow::Follow,
    leds: Leds,
}

impl Audio {
    pub fn new(registry: &mut Registry) -> anyhow::Result<Self> {
        let audio = Self::default();
        layer::register(registry, audio.capture.feed.clone())?;
        Ok(audio)
    }

    pub fn show(&mut self) {
        if !self.open {
            self.capture.scan();
        }
        self.open = true;
    }

    pub fn layer(&self) -> Layer {
        Layer::new(ID, serde_json::to_value(self.options.visual).unwrap())
    }

    fn source(&mut self, ui: &mut Ui, lang: &I18n) {
        let t = |key| lang.t(key);
        let busy = self.capture.busy();
        let scanning = self.capture.scanning();
        let input = &self.options.input;
        let old = input.clone();
        let label = match input {
            Input::Playback if !cfg!(windows) => t("audio-select"),
            Input::Playback => t("audio-system"),
            Input::Microphone => t("audio-mic"),
            Input::Output(_, name) | Input::Named(_, name) => name.clone(),
        };
        ui.horizontal_wrapped(|ui| {
            let input = &mut self.options.input;
            let width = (ui.available_width() - 186.).max(176.);
            ui.add_enabled_ui(!scanning && !self.capture.stopping(), |ui| {
                egui::ComboBox::from_id_salt("audio-input")
                    .width(width)
                    .height(380.)
                    .selected_text(&label)
                    .truncate()
                    .show_ui(ui, |ui| {
                        ui.set_max_width(width.max(310.));
                        for playback in [true, false] {
                            if playback && !cfg!(any(windows, target_os = "linux")) {
                                continue;
                            }
                            if !playback {
                                ui.separator();
                            }
                            let (category, default, key) = if playback {
                                ("audio-outputs", Input::Playback, "audio-system")
                            } else {
                                ("audio-inputs", Input::Microphone, "audio-mic")
                            };
                            ui.strong(t(category));
                            if !playback || cfg!(windows) {
                                ui.selectable_value(input, default, t(key));
                            }
                            for (i, device) in self
                                .capture
                                .inputs
                                .iter()
                                .filter(|d| d.playback() == playback)
                                .enumerate()
                            {
                                if let Some(name) = device.name()
                                    && ui
                                        .selectable_label(
                                            input.matches(device),
                                            format!("{}. {name}", i + 1),
                                        )
                                        .clicked()
                                {
                                    *input = device.clone();
                                }
                            }
                        }
                    })
                    .response
                    .on_hover_text(label);
            });
            if ui
                .add_enabled(!busy && !scanning, egui::Button::new(t("audio-scan")))
                .clicked()
            {
                self.capture.scan();
            }
            if busy {
                if ui
                    .add_enabled(!self.capture.stopping(), egui::Button::new(t("audio-stop")))
                    .clicked()
                {
                    self.stop();
                }
            } else if ui
                .add_enabled(
                    !scanning && (cfg!(windows) || *input != Input::Playback),
                    egui::Button::new(t("audio-start")),
                )
                .clicked()
            {
                self.listen();
            }
        });
        if !old.matches(&self.options.input) {
            self.switch(&old);
        }
        ui.horizontal_wrapped(|ui| {
            self.follow_toggle(ui, lang);
            ui.separator();
            if scanning {
                ui.weak(t("audio-scanning"));
            } else if self.capture.stopping() {
                ui.weak(t("audio-stopping"));
            } else if let Some(name) = self.capture.name() {
                ui.colored_label(crate::theme::accent(ui), t("audio-active"))
                    .on_hover_text(t("audio-session"));
                let meter = self.capture.feed.meter();
                let db = 20. * meter.rms.max(0.00001).log10();
                ui.add(egui::ProgressBar::new(((db + 72.) / 72.).clamp(0., 1.)).desired_width(96.));
                ui.monospace(format!("{db:4.0} dBFS"));
                if self.options.auto && meter.gain > 0. {
                    ui.monospace(format!("{:5.1}×", meter.gain));
                }
                if matches!(self.options.input, Input::Playback | Input::Microphone) {
                    ui.add(egui::Label::new(&name).truncate())
                        .on_hover_text(&name);
                }
            } else if busy {
                ui.weak(t("audio-starting"));
            } else if let Some(error) = &self.capture.error {
                ui.colored_label(ui.visuals().warn_fg_color, t("audio-error"))
                    .on_hover_text(error);
            } else {
                ui.weak(t("audio-demo")).on_hover_text(t("audio-session"));
                #[cfg(target_os = "linux")]
                ui.weak(t("audio-linux"));
                #[cfg(not(any(windows, target_os = "linux")))]
                ui.weak(t("audio-other"));
            }
        });
    }

    fn controls(&mut self, ui: &mut Ui, lang: &I18n) {
        let t = |key| lang.t(key);
        let opts = &mut self.options;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().slider_width = (ui.available_width() * 0.22).clamp(94., 220.);
            ui.checkbox(&mut opts.auto, t("audio-auto"))
                .on_hover_text(t("audio-auto-hint"));
            ui.label(t("audio-gain"));
            ui.add(
                egui::Slider::new(&mut opts.gain, 0.1..=100.)
                    .logarithmic(true)
                    .suffix("×")
                    .max_decimals(2),
            );
            ui.label(t("audio-smooth"));
            ui.add(egui::Slider::new(&mut opts.smoothing, 0..=750).suffix(" ms"));
        });
        self.capture
            .feed
            .set_response(opts.gain, opts.smoothing, opts.auto);
    }

    fn appearance(&mut self, ui: &mut Ui, lang: &I18n) {
        let v = &mut self.options.visual;
        let t = |key| lang.t(key);
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut v.native, false, t("audio-built-in"));
            ui.selectable_value(&mut v.native, true, t("audio-native"))
                .on_hover_text(t("program-eligibility"));
            ui.separator();
            if v.native {
                ui.label(t("sources-panel-style"));
                let mut style = usize::from(v.style);
                if crate::inspector::indexed(ui, lang, &mut style, pixel_sources::RHYTHM_STYLES) {
                    v.style = style as u8;
                }
            } else {
                ui.selectable_value(&mut v.mode, Mode::Spectrum, t("audio-spectrum"));
                ui.selectable_value(&mut v.mode, Mode::Mirror, t("audio-mirror"));
                ui.selectable_value(&mut v.mode, Mode::Wave, t("audio-wave"));
                ui.selectable_value(&mut v.mode, Mode::Peak, t("audio-peak"));
            }
        });
        if !v.native {
            ui.checkbox(&mut v.smooth, t("audio-transition"))
                .on_hover_text(t("audio-transition-hint"));
            ui.horizontal_wrapped(|ui| {
                ui.label(t("audio-palette"));
                ui.selectable_value(&mut v.palette, Palette::Solid, t("audio-solid"));
                ui.selectable_value(&mut v.palette, Palette::Gradient, t("audio-gradient"));
                ui.selectable_value(&mut v.palette, Palette::Rainbow, t("audio-rainbow"));
                if v.palette != Palette::Rainbow {
                    ui.color_edit_button_srgb(&mut v.color)
                        .on_hover_text(t("audio-color"));
                }
                if v.palette == Palette::Gradient {
                    ui.color_edit_button_srgb(&mut v.accent)
                        .on_hover_text(t("audio-accent"));
                }
            });
        }
    }

    fn preview(&mut self, ui: &mut Ui, registry: &Registry, size: (u32, u32)) {
        let frame = if self.capture.busy() {
            self.capture.feed.frame()
        } else {
            let t = ui.input(|i| i.time) as f32;
            Frame {
                bars: std::array::from_fn(|i| {
                    (0.55 + 0.4 * (t * 3. + i as f32 * 0.8).sin()) * (1. - i as f32 * 0.035)
                }),
                native: std::array::from_fn(|i| {
                    (0.55 + 0.4 * (t * 3. + i as f32 * 0.8).sin()) * (1. - i as f32 * 0.035)
                }),
                wave: std::array::from_fn(|i| (t * 4. + i as f32 * 0.33).sin() * 0.75),
                peak: 0.62 + 0.3 * (t * 3.).sin(),
            }
        };
        let mut pixels = vec![[0; 4]; (size.0 * size.1) as usize];
        let panel = registry.get("panel-rhythm").map(|d| d.prepare);
        self.options.visual.draw(frame, panel, size, &mut pixels);
        let rgb: Vec<_> = pixels.into_iter().map(|[r, g, b, _]| [r, g, b]).collect();
        let dims = egui::vec2(size.0 as f32, size.1 as f32);
        let scale = ((ui.available_width() - 12.).max(1.) / dims.x)
            .min((ui.ctx().content_rect().height() * 0.45).max(130.) / dims.y);
        let (area, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), dims.y * scale + 12.),
            egui::Sense::hover(),
        );
        let rect = egui::Rect::from_center_size(area.center(), dims * scale);
        self.leds
            .draw(&ui.painter_at(area), rect, size.0 as usize, &rgb);
    }
}

impl Editor {
    pub(super) fn audio_window(&mut self, ui: &mut Ui) {
        if !self.audio.open {
            return;
        }
        let scene_id = self.scene_id().map(String::from);
        let can_add = scene_id
            .as_ref()
            .and_then(|id| self.doc.scenes.get(id))
            .is_some_and(|s| s.layers.len() < 128);
        let size = self
            .doc
            .wall()
            .map(|w| w.size())
            .ok()
            .filter(|&(w, h)| w * h <= 4096)
            .unwrap_or((64, 16));
        let mut open = true;
        let mut new_scene = false;
        let mut standalone = false;
        let mut send = false;
        let target = self.scene_target();
        let busy = self.busy();
        let mut add = false;
        let bound = scene_id
            .as_ref()
            .filter(|id| self.held.scene_id() == Some(id.as_str()))
            .and_then(|id| {
                let scene = self.doc.scenes.get(id)?;
                let [layer] = scene.layers.as_slice() else {
                    return None;
                };
                if layer.kind != ID || layer.locked || !layer.visible {
                    return None;
                }
                Some((
                    id,
                    scene.name.clone(),
                    serde_json::from_value::<Visual>(layer.settings.clone()).ok()?,
                ))
            });
        let audio = &mut self.audio;
        if let Some((_, _, visual)) = &bound {
            audio.options.visual = *visual;
        }
        let mut title = self.lang.t("audio-title");
        if audio.capture.name().is_some() && !audio.capture.stopping() {
            title += &format!(" ({})", self.lang.t("audio-active"));
        }
        let response = egui::Window::new(title)
            .id(egui::Id::new("audio-eq"))
            .default_width(756.)
            .min_width(400.)
            .default_height(490.)
            .open(&mut open)
            .vscroll(true)
            .show(ui.ctx(), |ui| {
                ui.spacing_mut().interact_size.y = 26.;
                ui.spacing_mut().item_spacing = egui::vec2(8., 8.);
                ui.spacing_mut().button_padding = egui::vec2(10., 5.);
                audio.source(ui, &self.lang);
                audio.controls(ui, &self.lang);
                audio.leds.spacing = self.preview.leds.spacing;
                audio.preview(ui, &self.registry, size);
                if let Some((_, name, _)) = &bound {
                    ui.strong(name);
                }
                audio.appearance(ui, &self.lang);
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if self.held.direct_eq() || bound.is_some() {
                        if ui.button(self.lang.t(self.held.release_key())).clicked() {
                            self.held.stop();
                        }
                    } else {
                        send = ui
                            .add_enabled(
                                audio.can_show() && !busy && !self.snapshot.paused,
                                egui::Button::new(self.lang.t(target)),
                            )
                            .on_disabled_hover_text(self.lang.t("audio-send-hint"))
                            .clicked();
                    }
                    ui.separator();
                    standalone = ui.button(self.lang.t("audio-save-scene")).clicked();
                    new_scene = ui
                        .button(self.lang.t("audio-scene"))
                        .on_hover_text(self.lang.t("audio-hint"))
                        .clicked();
                    add = ui
                        .add_enabled(can_add, egui::Button::new(self.lang.t("add-layer")))
                        .clicked();
                });
            });
        audio.open = open;
        if let Some((id, _, before)) = bound
            && before != audio.options.visual
            && let Some(scene) = self.doc.scenes.get_mut(id)
            && let Some(settings) = scene.layers[0].settings.as_object_mut()
            && let Ok(serde_json::Value::Object(fields)) =
                serde_json::to_value(audio.options.visual)
        {
            settings.extend(fields);
        }
        if !open {
            if self.held.direct_eq() && !audio.options.follows() {
                self.held.stop();
            }
        } else if response.is_some_and(|r| r.inner.is_some()) {
            ui.ctx().request_repaint_after(Duration::from_millis(40));
        } else if audio.capture.busy() {
            ui.ctx().request_repaint_after(Duration::from_millis(300));
        }
        if self.held.direct_eq() && !audio.can_show() {
            self.held.stop();
        }
        if send || self.held.direct_eq() {
            let request = output::request(audio.options.visual, self.lang.t("audio-title"));
            if send {
                self.present(request);
                return;
            }
            self.held
                .show(&self.player, self.snapshot.playback_id, request);
        }
        if add || new_scene || standalone {
            let layer = self.audio.layer();
            if standalone {
                let scene = Scene {
                    name: self.lang.t("audio-title"),
                    layers: vec![layer],
                };
                let id = self.doc.insert_scene(scene);
                self.select_library(id);
                self.focus = Some(Tab::Scenes);
                return;
            } else if new_scene {
                let scene = Scene {
                    name: self.lang.t("audio-title"),
                    layers: vec![layer],
                };
                self.doc.add_scene(scene, self.settings.defaults.cue_ms);
                self.select(self.doc.playlist().items.len() - 1);
                self.focus = Some(Tab::Playlist);
                return;
            } else if let Some(scene) = scene_id.and_then(|id| self.doc.scenes.get_mut(&id)) {
                self.layer = scene.layers.len();
                scene.layers.push(layer);
                self.output = false;
            }
            self.focus = Some(Tab::Inspector);
        }
    }
}
