use super::{Clock, Fixture, Notice, Row, Styles, art, message, next};
use crate::{
    I18n,
    alert_template::{self, Insertion},
    football::feed::property,
    preview::led::mini_size,
};
use eframe::egui::{self, Ui};
use pixel_core::{Canvas, Control, PreparedScene, Registry};
use pixel_show::Project;
use std::time::Duration;

#[derive(Default)]
pub(in crate::football) struct Preview {
    clock: bool,
    sample: Option<Sample>,
}

#[derive(PartialEq)]
struct Key {
    size: (u32, u32),
    style: Styles,
    seconds: Option<i64>,
    game: Fixture,
    generation: u64,
}

struct Sample {
    key: Key,
    scene: PreparedScene,
    duration: u64,
    start: f64,
}

impl Preview {
    pub(in crate::football) fn show(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
        registry: &Registry,
        doc: &Project,
        rows: &[Row],
        styles: &mut Styles,
    ) {
        ui.collapsing(lang.t("fixture-style"), |ui| {
            ui.weak(lang.t("fixture-coach"));
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.clock, false, lang.t("fixture-template"));
                ui.selectable_value(&mut self.clock, true, lang.t("fixture-clock"));
            });
            let unix = chrono::Utc::now().timestamp();
            let game = next(rows, unix);
            let demo = Fixture {
                home: "AZ".into(),
                away: "FEY".into(),
                home_name: "AZ".into(),
                away_name: "Feyenoord".into(),
                kickoff_unix: unix - unix.rem_euclid(60) + 3600,
                ..Default::default()
            };
            let current = game.unwrap_or(&demo);
            ui.push_id(self.clock, |ui| {
                if self.clock {
                    styles.clock.controls(ui, lang);
                } else {
                    styles.notice.controls(ui, lang, current);
                }
            });
            let size = doc
                .wall()
                .map(|w| w.size())
                .ok()
                .filter(|(w, h)| w * h <= 16_384)
                .unwrap_or((64, 16));
            let now = ui.input(|i| i.time);
            if game.is_none() {
                ui.weak(lang.t("fixture-preview"));
            }
            let key = Key {
                size,
                style: styles.clone(),
                game: current.clone(),
                seconds: self
                    .clock
                    .then(|| game.map_or(299 - (now as i64 % 60), |g| g.kickoff_unix - unix)),
                generation: art::generation(),
            };
            if self.sample.as_ref().is_none_or(|s| s.key != key) {
                let (scene, duration) = if let Some(seconds) = key.seconds {
                    (styles.countdown(seconds, size), 1000)
                } else {
                    styles.notice.banner(Some(current), size, "")
                };
                let start = self
                    .sample
                    .as_ref()
                    .filter(|s| s.key.game == key.game && s.key.seconds == key.seconds)
                    .map_or(now, |s| {
                        now - (now - s.start) * duration as f64 / s.duration as f64
                    });
                self.sample = scene.prepare(registry, size).ok().map(|scene| Sample {
                    scene,
                    duration,
                    key,
                    start,
                });
            }
            if let Some(sample) = &self.sample {
                sample.draw(ui, now);
            }
        });
    }
}

impl Sample {
    fn draw(&self, ui: &mut Ui, now: f64) {
        let size = self.key.size;
        let dims = mini_size(
            size,
            egui::vec2(ui.available_width().clamp(12., 512.), 160.),
        );
        let (rect, _) = ui.allocate_exact_size(dims, egui::Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let mut frame = Canvas::default();
        self.scene.render(
            ((now - self.start) * 1000.) as u64 % self.duration,
            &mut frame,
        );
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0., egui::Color32::BLACK);
        let pitch = dims.x / size.0 as f32;
        for (i, &[r, g, b]) in frame.rgb.iter().enumerate() {
            if [r, g, b] == [0; 3] {
                continue;
            }
            let col = i as u32 % size.0;
            let row = i as u32 / size.0;
            let p = rect.min + egui::vec2(col as f32, row as f32) * pitch;
            painter.rect_filled(
                egui::Rect::from_min_size(p, egui::Vec2::splat(pitch)),
                0.,
                egui::Color32::from_rgb(r, g, b),
            );
        }
        let delay = if self.key.seconds.is_some() { 250 } else { 33 };
        ui.ctx().request_repaint_after(Duration::from_millis(delay));
    }
}

impl Notice {
    fn controls(&mut self, ui: &mut Ui, lang: &I18n, game: &Fixture) {
        let defaults = Self::default();
        let id = ui.id().with("fixture-pattern");
        alert_template::edit(
            ui,
            id,
            lang,
            &mut self.template,
            |s| message(s, game).map(drop),
            |ui, text| {
                let edit = Insertion::show(ui, text, &lang.t("fixture-template"), 280);
                let mut selected = None;
                ui.horizontal_wrapped(|ui| {
                    for token in [
                        "{home}",
                        "{away}",
                        "{date}",
                        "{time}",
                        "{home_name}",
                        "{away_name}",
                    ] {
                        if ui
                            .add_enabled(token.len() <= edit.room, egui::Button::new(token).small())
                            .clicked()
                        {
                            selected = Some(token);
                        }
                    }
                });
                if let Some(token) = selected {
                    edit.insert(ui, text, token);
                }
            },
        );
        property(
            ui,
            lang,
            "logos",
            "fixture-logos",
            Control::Toggle,
            &mut self.logos,
            defaults.logos,
        );
        ui.horizontal_wrapped(|ui| {
            ui.label(lang.t("fixture-speed"));
            let mut px = self.speed_tenths as f32 / 10.;
            if ui
                .add(
                    egui::DragValue::new(&mut px)
                        .range(10.0..=100.0)
                        .speed(0.1)
                        .fixed_decimals(1),
                )
                .changed()
            {
                self.speed_tenths = (px * 10.).round() as u32;
            }
            if self.speed_tenths != defaults.speed_tenths
                && ui.small_button(lang.t("fixture-reset")).clicked()
            {
                self.speed_tenths = defaults.speed_tenths;
            }
        });
        property(
            ui,
            lang,
            "face",
            "fixture-font",
            Control::Choice(&pixel_sources::CLOCK_FONTS[1..]),
            &mut self.font,
            defaults.font,
        );
        property(
            ui,
            lang,
            "size",
            "fixture-size",
            Control::Number(0, 64),
            &mut self.size,
            defaults.size,
        );
        property(
            ui,
            lang,
            "color",
            "fixture-color",
            Control::Color,
            &mut self.color,
            defaults.color,
        );
        if ui.small_button(lang.t("fixture-reset")).clicked() {
            alert_template::discard(ui, id);
            *self = Self::default();
        }
    }
}

impl crate::football::live::LiveMatch {
    pub(crate) fn fixture_inspector(
        &self,
        ui: &mut Ui,
        lang: &I18n,
        settings: &mut serde_json::Value,
    ) {
        let mut custom = settings.get("notice").is_some();
        if ui.checkbox(&mut custom, lang.t("fixture-custom")).changed()
            && !custom
            && let Some(fields) = settings.as_object_mut()
        {
            fields.remove("notice");
        }
        if custom {
            let mut notice: Notice = serde_json::from_value(settings["notice"].clone())
                .unwrap_or_else(|_| self.options.prematch.notice.clone());
            let sample = Fixture {
                home: "AZ".into(),
                away: "FEY".into(),
                home_name: "AZ".into(),
                away_name: "Feyenoord".into(),
                kickoff_unix: 1_800_000_000,
                ..Default::default()
            };
            notice.controls(ui, lang, &sample);
            if !settings.is_object() {
                *settings = serde_json::json!({});
            }
            settings["notice"] = serde_json::json!(notice);
        } else {
            ui.weak(lang.t("fixture-linked"));
        }
    }
}

impl Clock {
    fn controls(&mut self, ui: &mut Ui, lang: &I18n) {
        let defaults = Self::default();
        property(
            ui,
            lang,
            "caption",
            "fixture-caption",
            Control::Text,
            &mut self.caption,
            defaults.caption,
        );
        property(
            ui,
            lang,
            "face",
            "fixture-font",
            Control::Choice(&pixel_sources::CLOCK_FONTS[1..]),
            &mut self.font,
            defaults.font,
        );
        property(
            ui,
            lang,
            "size",
            "fixture-size",
            Control::Number(0, 64),
            &mut self.size,
            defaults.size,
        );
        property(
            ui,
            lang,
            "color",
            "fixture-color",
            Control::Color,
            &mut self.color,
            defaults.color,
        );
        property(
            ui,
            lang,
            "accent",
            "fixture-accent",
            Control::Color,
            &mut self.accent,
            defaults.accent,
        );
        if ui.small_button(lang.t("fixture-reset")).clicked() {
            *self = Self::default();
        }
    }
}
