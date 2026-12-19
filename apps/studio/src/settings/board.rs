use super::{Editor, Tab, Ui, egui};
use crate::{held::Request, inspector};
use pixel_core::{Descriptor, Layer, Scene};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

mod dock;
mod variables;
pub(super) use dock::Widgets;

pub(crate) const MODES: [&str; 5] = ["clock", "date", "weather", "lamp", "alarm"];

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct Presets(pub(super) BTreeMap<String, Value>);

impl Presets {
    pub(super) fn settings(&self, source: &Descriptor, language: &str) -> Value {
        let mut values = source.defaults.clone();
        if matches!(source.id, "date" | "clock") {
            values["language"] = language.into();
        }
        if let Some(saved) = self.0.get(source.id).and_then(Value::as_object) {
            for field in &source.fields {
                if let Some(value) = saved.get(field.key) {
                    values[field.key] = value.clone();
                }
            }
        }
        values
    }
}

fn adjust(values: &mut Value, action: &str) -> bool {
    let (key, step, default, min, max) = match action {
        "brightness-up" => ("brightness", 10, 65, 0, 100),
        "brightness-down" => ("brightness", -10, 65, 0, 100),
        "warmer" => ("kelvin", -500, 4000, 1800, 10000),
        "cooler" => ("kelvin", 500, 4000, 1800, 10000),
        _ => return false,
    };
    if key == "kelvin" {
        values["custom"] = false.into();
    }
    let old = values[key].as_i64().unwrap_or(default);
    values[key] = old.saturating_add(step).clamp(min, max).into();
    true
}

impl super::EditorDefaults {
    pub(crate) fn widget_opacity(&self, key: &str) -> u8 {
        self.widget_opacity
            .get(key)
            .copied()
            .unwrap_or(100)
            .min(100)
    }
}

impl Editor {
    fn board_scene(&self, kind: &str) -> Option<Scene> {
        let source = self.registry.get(kind)?;
        let values = self
            .settings
            .defaults
            .board
            .settings(source, self.lang.locale());
        let mut layer = Layer::new(kind, values);
        layer.opacity = self.settings.defaults.widget_opacity(kind);
        Some(Scene {
            name: self.lang.t(source.title),
            layers: vec![layer],
        })
    }

    pub fn show_board(&mut self, action: &str) -> bool {
        if self.busy() || self.snapshot.paused {
            return false;
        }
        let mode = MODES.into_iter().find(|&m| m == action).unwrap_or("lamp");
        if mode == "weather" && !self.weather_ready() {
            return false;
        }
        let Some(mut scene) = self.board_scene(mode) else {
            return false;
        };
        if mode != action {
            let values = &mut scene.layers[0].settings;
            if !adjust(values, action) {
                return false;
            }
            self.settings
                .defaults
                .board
                .0
                .insert(mode.into(), values.clone());
            self.settings.publish_widget(mode, values);
            self.settings.dirty = true;
        }
        self.settings.board = Some(mode);
        self.message.clear();
        self.present(Request { id: None, scene });
        self.message.is_empty()
    }

    fn widget_settings(&mut self, ui: &mut Ui, mode: &'static str) {
        if mode == "weather" {
            self.weather_config(ui);
        }
        let Some(source) = self.registry.get(mode) else {
            return;
        };
        let mut values = self
            .settings
            .defaults
            .board
            .settings(source, self.lang.locale());
        let before = values.clone();
        ui.push_id(mode, |ui| {
            inspector::settings(ui, &self.lang, &self.registry, source, &mut values);
        });
        if mode == "lamp" {
            ui.weak(self.lang.t("board-lamp-hint"));
        }
        if values != before {
            self.settings.publish_widget(mode, &values);
            self.settings.defaults.board.0.insert(mode.into(), values);
            self.settings.dirty = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_core::Registry;

    #[test]
    fn calendar_widgets_follow_the_interface_until_a_language_is_saved() -> anyhow::Result<()> {
        let mut reg = Registry::default();
        pixel_sources::register(&mut reg)?;
        for id in ["clock", "date"] {
            let source = reg.get(id).unwrap();
            let mut presets = Presets::default();
            let field = source.fields.iter().find(|f| f.key == "language").unwrap();
            let pixel_core::Control::Choice(options) = field.kind else {
                panic!("calendar language choices missing");
            };
            for language in crate::i18n::Language::ALL {
                let lang = crate::I18n::new(language);
                let code = lang.locale();
                assert!(options.iter().any(|&(value, _)| value == code));
                assert_eq!(presets.settings(source, code)["language"], code);
            }
            for saved in ["en", "nl", "pl"] {
                presets
                    .0
                    .insert(id.into(), serde_json::json!({"language": saved}));
                assert_eq!(presets.settings(source, "pt-BR")["language"], saved);
            }
        }
        Ok(())
    }

    #[test]
    fn new_widgets_and_layers_are_transparent_and_saved_choices_take_priority() -> anyhow::Result<()>
    {
        let mut reg = Registry::default();
        pixel_sources::register(&mut reg)?;
        pixel_sources::WeatherData::default().register(&mut reg)?;
        pixel_sources::Counters::default().register(&mut reg)?;
        let defaults = crate::settings::EditorDefaults::default();
        for id in ["clock", "date", "weather", "social"] {
            let source = reg.get(id).unwrap();
            assert_eq!(defaults.layer_settings(source)["transparent"], true, "{id}");
            if id != "social" {
                let mut presets = Presets::default();
                assert_eq!(presets.settings(source, "nl")["transparent"], true, "{id}");
                presets
                    .0
                    .insert(id.into(), serde_json::json!({"transparent": false}));
                assert_eq!(presets.settings(source, "nl")["transparent"], false, "{id}");
            }
        }
        Ok(())
    }

    #[test]
    fn lamp_commands_remember_color_and_bound_temperature_and_brightness() -> anyhow::Result<()> {
        let mut reg = Registry::default();
        pixel_sources::register(&mut reg)?;
        pixel_sources::WeatherData::default().register(&mut reg)?;
        let mut presets = Presets::default();
        let lamp = reg.get("lamp").unwrap();
        let mut values = presets.settings(lamp, "en");
        values["custom"] = true.into();
        assert!(adjust(&mut values, "brightness-up"));
        assert_eq!(values["brightness"], 75);
        assert_eq!(values["custom"], true);
        assert!(adjust(&mut values, "warmer"));
        assert_eq!(values["kelvin"], 3500);
        assert_eq!(values["custom"], false);
        for (command, key, limit) in [
            ("cooler", "kelvin", 10000),
            ("warmer", "kelvin", 1800),
            ("brightness-down", "brightness", 0),
            ("brightness-up", "brightness", 100),
        ] {
            for _ in 0..22 {
                assert!(adjust(&mut values, command));
            }
            assert_eq!(values[key], limit);
        }
        assert!(!adjust(&mut values, "bogus"));
        presets.0.insert("lamp".into(), values.clone());
        let restored: Presets = ron::from_str(&ron::to_string(&presets)?)?;
        assert_eq!(restored.settings(lamp, "nl"), values);
        for id in MODES {
            let source = reg.get(id).unwrap();
            let settings = restored.settings(source, "nl");
            if matches!(id, "date" | "clock") {
                assert_eq!(settings["language"], "nl");
            }
            let scene = Scene {
                name: id.into(),
                layers: vec![Layer::new(id, settings)],
            };
            scene.prepare(&reg, (64, 16))?;
        }
        Ok(())
    }
}
