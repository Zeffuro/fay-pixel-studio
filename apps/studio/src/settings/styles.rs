use super::{Editor, EditorDefaults, I18n, Ui, egui, text::valid_style};
use crate::{
    football::feed::{Lettering, MatchMessages, Options, Palette},
    stream::{self, Rules},
};
use pixel_core::{Descriptor, Registry};
use pixel_stream::social::Platform;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod picker;
pub(super) mod portable;
#[cfg(test)]
mod tests;
pub(super) use picker::Picker;

type Fields = BTreeMap<String, Value>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct Book(BTreeMap<String, Style>);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Message {
    fields: Fields,
    template: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Style {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    visuals_only: bool,
    text: Fields,
    widgets: BTreeMap<String, Fields>,
    opacity: BTreeMap<String, u8>,
    social: [Fields; 4],
    messages: BTreeMap<String, Message>,
    football: Option<Palette>,
    #[serde(default)]
    lettering: Lettering,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    match_messages: Option<MatchMessages>,
}

#[derive(Default)]
struct Wording {
    stream: bool,
    football: bool,
}

const GROUPS: [&str; 4] = [
    "styles-text",
    "styles-widgets",
    "styles-alerts",
    "styles-football",
];
const WIDGETS: [&str; 4] = ["clock", "date", "weather", "alarm"];
const BUILTINS: [(&str, [u8; 3], [u8; 3]); 4] = [
    ("Feyenoord", [255; 3], [255, 86, 105]),
    ("Calm", [214, 255, 238], [112, 185, 174]),
    ("Stream", [248, 228, 255], [237, 121, 188]),
    ("High contrast", [255; 3], [255, 219, 104]),
];

fn style_key(source: &Descriptor, key: &str) -> bool {
    match source.id {
        "text" => !matches!(key, "text" | "input" | "path"),
        "clock" => !matches!(
            key,
            "pattern" | "format" | "language" | "hour24" | "seconds"
        ),
        "weather" if matches!(key, "frost" | "cool" | "mild" | "hot" | "extreme") => true,
        "social" | "weather" | "date" | "alarm" => {
            matches!(
                key,
                "font" | "size" | "transparent" | "color" | "accent" | "secondary" | "custom"
            )
        }
        _ => false,
    }
}

fn fields(source: &Descriptor, values: &Value) -> Fields {
    source
        .fields
        .iter()
        .filter_map(|field| {
            let key = field.key;
            if !style_key(source, key) {
                return None;
            }
            let value = values.get(key).unwrap_or(&source.defaults[key]);
            valid_style(field, value).then(|| (key.to_owned(), value.clone()))
        })
        .collect()
}

fn merge(source: &Descriptor, dest: &mut Value, saved: &Fields) {
    for field in &source.fields {
        if let Some(value) = saved.get(field.key)
            && valid_style(field, value)
            && style_key(source, field.key)
        {
            dest[field.key] = value.clone();
        }
    }
}

struct Current<'a> {
    registry: &'a Registry,
    lang: &'a I18n,
    defaults: &'a mut EditorDefaults,
    rules: &'a mut Rules,
    football: &'a mut Options,
}

impl Current<'_> {
    fn capture(&self) -> Style {
        let d = &self.defaults;
        let (football, lettering) = self.football.style();
        let mut style = Style {
            football,
            lettering,
            match_messages: Some(MatchMessages::capture(self.football)),
            ..Default::default()
        };
        if let Some(text) = self.registry.get("text") {
            style.text = fields(text, &d.layer_settings(text));
            stream::visit_styles(self.lang, &mut Rules::new(), |id, fallback| {
                let rule = self.rules.get(id).unwrap_or(fallback);
                style.messages.insert(
                    id.into(),
                    Message {
                        fields: fields(text, &rule.text_settings(self.registry)),
                        template: rule.template.clone(),
                    },
                );
            });
        }
        for id in WIDGETS {
            if let Some(source) = self.registry.get(id) {
                style.widgets.insert(
                    id.into(),
                    fields(source, &d.board.settings(source, self.lang.locale())),
                );
                style.opacity.insert(id.into(), d.widget_opacity(id));
            }
        }
        if let Some(social) = self.registry.get("social") {
            for (slot, source) in style.social.iter_mut().zip(d.social.styles()) {
                *slot = fields(social, source);
            }
            for platform in Platform::ALL {
                style
                    .opacity
                    .insert(platform.name().into(), d.widget_opacity(platform.name()));
            }
        }
        style
    }

    fn apply(&mut self, style: &Style, groups: [bool; 4], wording: &Wording) {
        let d = &mut self.defaults;
        if let Some(text) = self.registry.get("text") {
            if groups[0] {
                let mut values = d.layer_settings(text);
                merge(text, &mut values, &style.text);
                d.text.0 = fields(text, &values);
                d.text.0.retain(|key, value| text.defaults[key] != *value);
            }
            if groups[2] {
                stream::visit_styles(self.lang, self.rules, |id, rule| {
                    let Some(msg) = style.messages.get(id) else {
                        return;
                    };
                    let mut values = rule.text_settings(self.registry);
                    merge(text, &mut values, &msg.fields);
                    rule.color = pixel_sources::color(&values["color"], rule.color);
                    rule.speed = values["speed"].as_u64().unwrap_or(rule.speed as u64) as u16;
                    rule.lettering = fields(text, &values);
                    rule.lettering.remove("speed");
                    rule.lettering.remove("color");
                    if wording.stream && !style.visuals_only {
                        rule.template = msg.template.clone();
                    }
                });
            }
        }
        if groups[1] {
            for key in WIDGETS.into_iter().chain(Platform::ALL.map(Platform::name)) {
                if let Some(opacity) = style.opacity.get(key) {
                    d.widget_opacity.insert(key.into(), (*opacity).min(100));
                }
            }
            for key in WIDGETS.into_iter().chain(["social"]) {
                let Some(source) = self.registry.get(key) else {
                    continue;
                };
                if key == "social" {
                    for (dest, saved) in d.social.styles_mut().zip(&style.social) {
                        merge(source, dest, saved);
                    }
                } else if let Some(saved) = style.widgets.get(key) {
                    merge(source, d.board.0.entry(key.to_owned()).or_default(), saved);
                }
            }
        }
        if groups[3] {
            self.football.set_style(style.football, style.lettering);
            if let Some(messages) = &style.match_messages {
                messages.apply(self.football, wording.football);
            }
        }
    }
}

impl Style {
    fn recolor(&mut self, index: usize) {
        let (_, color, accent) = BUILTINS[index];
        self.apply_palette(color, accent);
    }

    fn apply_palette(&mut self, color: [u8; 3], accent: [u8; 3]) {
        for map in std::iter::once(&mut self.text)
            .chain(self.widgets.values_mut())
            .chain(self.social.iter_mut())
            .chain(self.messages.values_mut().map(|m| &mut m.fields))
        {
            for (key, value) in [
                ("font", json!("tiny5")),
                ("color", json!(color)),
                ("accent", json!(accent)),
                ("secondary", json!(accent)),
            ] {
                if let Some(field) = map.get_mut(key) {
                    *field = value;
                }
            }
        }
        self.football = Some(Palette::new(color, accent));
        self.lettering.recolor(color);
        if let Some(messages) = &mut self.match_messages {
            messages.recolor(color, accent);
        }
    }
}

impl Editor {
    pub(super) fn styles_ui(&mut self, ui: &mut Ui) {
        let mut current = Current {
            registry: &self.registry,
            lang: &self.lang,
            defaults: &mut self.settings.defaults,
            rules: &mut self.stream.rules,
            football: &mut self.live_match.options,
        };
        if self.settings.style_picker.ui(ui, &mut current) {
            if let Some(alarm) = self.registry.get("alarm") {
                self.settings.publish_widget(
                    "alarm",
                    &self
                        .settings
                        .defaults
                        .board
                        .settings(alarm, self.lang.locale()),
                );
            }
            self.settings.dirty = true;
        }
    }
}
