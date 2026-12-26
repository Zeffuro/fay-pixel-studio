use crate::{Editor, inspector};
use eframe::egui::{self, Ui};
use pixel_core::{Canvas, Layer, PreparedScene, Scene};
use pixel_show::playback::Interrupt;
use pixel_sources::PANEL_TEXT;
use serde_json::Value;

pub(super) struct QuickText {
    pub open: bool,
    pub kind: &'static str,
    last_kind: &'static str,
    drafts: std::collections::BTreeMap<&'static str, Value>,
    values: Value,
    seconds: u8,
    busy: bool,
    preview: Option<(Scene, PreparedScene, std::time::Instant)>,
    canvas: Canvas,
    leds: crate::preview::led::Leds,
}

impl Default for QuickText {
    fn default() -> Self {
        Self {
            kind: PANEL_TEXT,
            last_kind: PANEL_TEXT,
            drafts: Default::default(),
            open: false,
            values: Value::Null,
            seconds: 8,
            busy: false,
            preview: None,
            canvas: Canvas::default(),
            leds: Default::default(),
        }
    }
}

impl QuickText {
    pub fn open_text(&mut self) {
        if !matches!(self.kind, PANEL_TEXT | "text") {
            self.kind = PANEL_TEXT;
        }
        self.open = true;
    }

    fn select_draft(&mut self, defaults: &Value) {
        if self.last_kind != self.kind {
            let old = self.last_kind;
            self.drafts.insert(old, self.values.take());
            self.last_kind = self.kind;
            self.values = self
                .drafts
                .remove(self.kind)
                .filter(Value::is_object)
                .unwrap_or_else(|| defaults.clone());
            if matches!(
                (old, self.kind),
                (PANEL_TEXT, "text") | ("text", PANEL_TEXT)
            ) {
                let src = &self.drafts[old];
                for key in ["text", "font"] {
                    if let Some(value) = src.get(key) {
                        self.values[key] = value.clone();
                    }
                }
                let (from, to) = if old == PANEL_TEXT {
                    ("foreground", "color")
                } else {
                    ("color", "foreground")
                };
                if let Some(color) = src.get(from) {
                    self.values[to] = color.clone();
                }
            }
        }
        if self.values.is_null() {
            self.values = defaults.clone();
        }
    }
}

impl Editor {
    pub(super) fn quick_text_window(&mut self, ui: &mut Ui) {
        let draft = &mut self.quick_text;
        if !draft.open {
            return;
        }
        let mut open = true;
        let t = |key| self.lang.t(key);
        egui::Window::new(t(if matches!(draft.kind, PANEL_TEXT | "text") {
            "quick-text"
        } else {
            "test-panel"
        }))
        .id(egui::Id::new("quick-text"))
        .open(&mut open)
        .default_width(430.0)
        .min_width(290.0)
        .collapsible(false)
        .show(ui.ctx(), |ui| {
            ui.horizontal_wrapped(|ui| {
                crate::theme::tab_value(ui, &mut draft.kind, PANEL_TEXT, t("panel-lettering"));
                crate::theme::tab_value(ui, &mut draft.kind, "text", t("styled-text"));
                let label = if matches!(draft.kind, PANEL_TEXT | "text") {
                    t("test-panel")
                } else {
                    self.registry
                        .get(draft.kind)
                        .map_or_else(String::new, |d| t(d.title))
                };
                ui.menu_button(label, |ui| {
                    for id in [
                        "panel-clock",
                        "panel-rhythm",
                        "panel-rhythm-frame",
                        "panel-score",
                        "panel-stopwatch",
                    ] {
                        if let Some(d) = self.registry.get(id)
                            && ui
                                .selectable_value(&mut draft.kind, id, t(d.title))
                                .clicked()
                        {
                            ui.close();
                        }
                    }
                });
            });
            let Some(desc) = self.registry.get(draft.kind) else {
                return;
            };
            draft.select_draft(&desc.defaults);
            if matches!(draft.kind, "panel-rhythm" | "panel-rhythm-frame") {
                ui.weak(t("rhythm-demo"));
            }
            egui::ScrollArea::vertical()
                .id_salt(draft.kind)
                .max_height((ui.ctx().content_rect().height() - 330.).clamp(115., 490.))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    inspector::settings(ui, &self.lang, &self.registry, desc, &mut draft.values);
                    if draft.kind == PANEL_TEXT {
                        ui.weak(t("text-native-hint"));
                    }
                });
            inspector::row(ui, &t("duration"), |ui| {
                ui.add(
                    egui::DragValue::new(&mut draft.seconds)
                        .range(1..=10)
                        .suffix(" s"),
                )
            });
            let scene = Scene {
                name: t(desc.title),
                layers: vec![Layer::new(draft.kind, draft.values.clone())],
            };
            let s = &self.snapshot;
            let ready = s.playing && !s.paused && !s.uploading && s.event.is_none();
            let (w, h) = s.size;
            let size = if w > 0 && h > 0 && w * h <= 4096 {
                s.size
            } else {
                (64, 16)
            };
            if draft
                .preview
                .as_ref()
                .is_none_or(|(last, prepared, _)| last != &scene || prepared.size() != size)
            {
                draft.preview = match scene.prepare(&self.registry, size) {
                    Ok(p) => Some((scene.clone(), p, std::time::Instant::now())),
                    Err(e) => {
                        ui.colored_label(ui.visuals().warn_fg_color, format!("{e:#}"));
                        None
                    }
                };
            }
            if let Some((_, prepared, clock)) = &draft.preview {
                prepared.render(clock.elapsed().as_millis() as u64, &mut draft.canvas);
                let dims = egui::vec2(size.0 as f32, size.1 as f32);
                let scale = ((ui.available_width() - 12.) / dims.x).min(130. / dims.y);
                let (area, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), dims.y * scale + 12.),
                    egui::Sense::hover(),
                );
                let rect = egui::Rect::from_center_size(area.center(), dims * scale);
                draft.leds.spacing = self.preview.leds.spacing;
                draft.leds.draw(
                    &ui.painter_at(area),
                    rect,
                    size.0 as usize,
                    &draft.canvas.rgb,
                );
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(50));
            }
            ui.separator();
            let fallback = matches!(draft.kind, "panel-stopwatch" | "text")
                || draft.values["native"].as_bool() == Some(false);
            let key = if !self.devices.live {
                "preview"
            } else if fallback || !s.native || size != (64, 16) {
                "test-rendered"
            } else if matches!(draft.kind, PANEL_TEXT | "panel-score") {
                "native-playing"
            } else {
                "program-playing"
            };
            ui.weak(t(key));
            if ui
                .add_enabled(
                    ready && draft.preview.is_some(),
                    egui::Button::new(t("test-show")),
                )
                .clicked()
            {
                let event = Interrupt {
                    scene,
                    duration_ms: u64::from(draft.seconds) * 1000,
                    slot: None,
                };
                draft.busy = !self.player.interrupt_many_for(s.playback_id, vec![event]);
                if !draft.busy && matches!(draft.kind, PANEL_TEXT | "text") {
                    draft.open = false;
                }
            }
            if !ready || draft.busy {
                ui.weak(t("quick-busy"));
            }
        });
        draft.open &= open;
    }
}

#[test]
fn switching_text_modes_keeps_lettering_and_separate_effects() {
    let mut quick = QuickText::default();
    quick.select_draft(&serde_json::json!({
        "text": "IJssel",
        "foreground": [42, 51, 255],
        "font": "tiny",
        "effect": "snow"
    }));
    quick.kind = "text";
    quick.select_draft(&serde_json::json!({"outline": 1}));
    assert_eq!(quick.values["color"], serde_json::json!([42, 51, 255]));
    assert_eq!(quick.values["font"], "tiny");
    quick.values["text"] = "FEY".into();
    quick.kind = PANEL_TEXT;
    quick.select_draft(&Value::Null);
    assert_eq!(quick.values["text"], "FEY");
    assert_eq!(quick.values["effect"], "snow");
    assert!(quick.values.get("outline").is_none());
}
