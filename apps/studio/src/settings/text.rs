use super::{EditorDefaults, I18n, Settings, Ui};
use pixel_core::{Control, Descriptor, Field, Registry};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct TextDefaults(pub(super) BTreeMap<String, Value>);

pub(super) fn valid_style(field: &Field, value: &Value) -> bool {
    match field.kind {
        Control::Number(min, max) => value.as_i64().is_some_and(|n| (min..=max).contains(&n)),
        Control::Color => value.as_array().is_some_and(|rgb| {
            rgb.len() == 3 && rgb.iter().all(|v| v.as_u64().is_some_and(|n| n <= 255))
        }),
        Control::Toggle => value.is_boolean(),
        Control::Choice(choices) if field.key != "input" => value.as_str().is_some_and(|name| {
            choices.iter().any(|&(id, _)| id == name)
                || (field.key == "font"
                    && name.starts_with("system:")
                    && (8..=512).contains(&name.len()))
        }),
        _ => false,
    }
}

impl EditorDefaults {
    pub(crate) fn layer_settings(&self, source: &Descriptor) -> Value {
        let mut values = source.defaults.clone();
        if source.id == "text" {
            for field in &source.fields {
                if let Some(value) = self.text.0.get(field.key)
                    && valid_style(field, value)
                {
                    values[field.key] = value.clone();
                }
            }
        }
        values
    }
}

impl Settings {
    pub(crate) fn prefer_text(&mut self, registry: &Registry, values: &Value) {
        let Some(text) = registry.get("text") else {
            return;
        };
        let mut overrides = BTreeMap::new();
        for field in &text.fields {
            let value = &values[field.key];
            // Legacy layers omitted repeat for single-pass scrolling.
            if field.key == "repeat" && value.is_null() {
                overrides.insert(field.key.into(), false.into());
            } else if valid_style(field, value) && *value != text.defaults[field.key] {
                overrides.insert(field.key.into(), value.clone());
            }
        }
        if self.defaults.text.0 != overrides {
            self.defaults.text = TextDefaults(overrides);
            self.dirty = true;
        }
    }

    pub(super) fn text_preferences(&mut self, ui: &mut Ui, lang: &I18n, registry: &Registry) {
        let Some(text) = registry.get("text") else {
            return;
        };
        let current = self.defaults.layer_settings(text);
        let mut values = current.clone();
        crate::inspector::text_style(ui, lang, registry, &mut values, false);
        if values != current {
            self.prefer_text(registry, &values);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn text_defaults_are_reachable_and_fit_compact_and_wide_forms() {
        use super::super::{Category, Setting};
        use crate::i18n::Language;
        use eframe::egui;
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry).unwrap();
        let mut settings = Settings {
            category: Category::Text,
            ..Default::default()
        };
        settings.defaults.text.0.extend([
            (
                "font".into(),
                json!("system:A very long font family name with many modifiers Bold Extended"),
            ),
            ("shadow".into(), json!(true)),
            ("outline".into(), json!(1)),
        ]);
        let original = settings.defaults.text.clone();
        let ctx = egui::Context::default();
        for choice in [Language::English, Language::German, Language::Dutch] {
            let lang = I18n::new(choice);
            assert!(matches!(
                settings.results(&lang).as_slice(),
                [(Category::Text, Setting::TextDefaults)]
            ));
            for width in [128., 240., 300., 600., 770.] {
                let _ = ctx.run_ui(Default::default(), |ui| {
                    ui.set_width(width);
                    super::super::window::spacing(ui);
                    settings.text_preferences(ui, &lang, &registry);
                    assert!(
                        ui.min_rect().width() <= width + 1.,
                        "requested {width}, used {}",
                        ui.min_rect().width()
                    );
                });
                assert_eq!(settings.defaults.text, original);
                assert!(!settings.dirty);
            }
        }
    }

    #[test]
    fn new_text_inherits_only_valid_style_and_motion_across_restarts() {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry).unwrap();
        let text = registry.get("text").unwrap();
        let mut settings = Settings::new(ron::from_str("()").unwrap());
        let existing = settings.defaults.layer_settings(text);
        let mut source = json!({
            "text": "private", "input": "file", "path": "private.txt",
            "_runs": [{"text": "private"}], "_icons": ["private"], "unknown": "private",
            "font": "system:My Font", "size": 18, "color": [6, 7, 8], "letter_spacing": -2,
            "edges": "dither", "outline": 1, "shadow": true, "shadow_x": -3,
            "ticker": true, "speed": 100, "direction": "up-left", "repeat": true,
            "repeat_mode": "continuous", "gap": 12
        });
        settings.prefer_text(&registry, &source);
        assert!(settings.dirty);
        let saved = ron::to_string(&settings.defaults).unwrap();
        assert!(!saved.contains("private"));
        let restored: EditorDefaults = ron::from_str(&saved).unwrap();
        let mut expected = existing.clone();
        for field in &text.fields {
            if !matches!(field.key, "input" | "path" | "text") && !source[field.key].is_null() {
                expected[field.key] = source[field.key].clone();
            }
        }
        source["font"] = "tiny".into();
        assert_eq!(restored.layer_settings(text), expected);
        assert_eq!(existing, text.defaults);
        for desc in registry.iter().filter(|d| d.id != "text") {
            assert_eq!(restored.layer_settings(desc), desc.defaults);
        }
        settings.prefer_text(&registry, &text.defaults);
        assert_eq!(settings.defaults.layer_settings(text), text.defaults);
    }

    #[test]
    fn legacy_single_pass_is_preserved_and_invalid_preferences_cannot_supply_input() {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry).unwrap();
        let text = registry.get("text").unwrap();
        let mut settings = Settings::default();
        settings.prefer_text(
            &registry,
            &json!({
                "ticker": true,
                "shadow": true,
                "size": 999,
                "font": "bad"
            }),
        );
        settings.defaults.text.0.extend([
            ("input".into(), json!("file")),
            ("text".into(), json!("private")),
            ("path".into(), json!("private")),
            ("_runs".into(), json!([{"text": "private"}])),
            ("color".into(), json!([999, 7, 0])),
        ]);
        let mut expected = text.defaults.clone();
        expected["repeat"] = false.into();
        expected["ticker"] = true.into();
        expected["shadow"] = true.into();
        assert_eq!(settings.defaults.layer_settings(text), expected);
    }
}
