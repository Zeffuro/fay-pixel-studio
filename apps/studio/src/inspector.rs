use crate::i18n::I18n;
use eframe::egui::{self, Color32, DragValue, RichText, Slider, Ui};
use pixel_core::{Descriptor, Field, Layer, Registry, validate_size};
use serde_json::Value;
use std::ops::RangeInclusive;
mod animation;
mod color;
mod controls;
pub(crate) use color::edit as edit_color;
pub(crate) use controls::setting;
mod direction;
mod lettering;
pub(crate) use lettering::variable_token;
mod picker;
mod social;
pub(crate) use picker::{arrow, indexed, stepper};

const WARNING: Color32 = Color32::from_rgb(251, 190, 108);

#[derive(Default)]
pub struct InspectorAction {
    pub pixels: bool,
    pub rename: bool,
    pub media: Option<crate::media::Replacement>,
    pub prefer_text: bool,
    pub configure: bool,
    pub refresh_metric: bool,
}

pub fn inspector(
    ui: &mut Ui,
    i18n: &I18n,
    registry: &Registry,
    layer: &mut Layer,
    stage: (u32, u32),
    panel_layer: bool,
) -> InspectorAction {
    let mut action = InspectorAction::default();
    let descriptor = registry.get(&layer.kind);
    let panel_id = ui.make_persistent_id(("inspector", &layer.kind));
    ui.push_id(panel_id, |ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        ui.spacing_mut().interact_size.y = 23.0;
        ui.visuals_mut().widgets.active.fg_stroke.color = crate::theme::accent(ui);
        let title = if layer.component_id().is_some() {
            i18n.t("scene-component")
        } else {
            descriptor.map_or_else(|| layer.kind.clone(), |d| i18n.t(d.title))
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(title)
                    .strong()
                    .color(crate::theme::accent(ui)),
            );
            if !layer.locked {
                action.rename = ui.small_button(i18n.t("layer-rename")).clicked();
            }
        });
        if !layer.name.is_empty() {
            ui.add(egui::Label::new(&layer.name).truncate());
        }
        if layer.locked {
            ui.weak(i18n.t("inspector-locked"));
            if ui.button(i18n.t("inspector-unlock")).clicked() {
                layer.locked = false;
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut layer.visible, i18n.t("inspector-visible"));
            if ui.button(i18n.t("inspector-lock")).clicked() {
                layer.locked = true;
            }
        });
        if layer.locked {
            return;
        }
        if let Some(descriptor) = descriptor {
            if descriptor.id == "pixel-art" {
                action.pixels = ui.button(i18n.t("art-edit")).clicked();
            }
            let rectangle = descriptor.id == "solid"
                && layer.settings["shape"].as_str().unwrap_or("rectangle") == "rectangle"
                && layer.fills_stage(stage);
            if descriptor.id == "media" && (layer.settings.is_object() || layer.settings.is_null())
            {
                action.media = crate::media::file_picker(ui, i18n, &layer.settings);
            }
            if let Some(key) = match descriptor.id {
                "social" => Some("social-title"),
                "weather" => Some("weather-settings"),
                _ => None,
            } {
                ui.horizontal_wrapped(|ui| {
                    action.configure = ui.button(i18n.t(key)).clicked();
                    if descriptor.id == "social" && social::specific(&layer.settings) {
                        action.refresh_metric = ui.button(i18n.t("social-read")).clicked();
                    }
                });
            }
            settings(ui, i18n, registry, descriptor, &mut layer.settings);
            if descriptor.id == "text" && layer.settings.is_object() {
                action.prefer_text = ui
                    .small_button(i18n.t("text-default-save"))
                    .on_hover_text(i18n.t("settings-text-hint"))
                    .clicked();
            }
            if descriptor.id == "media" {
                correction(ui, i18n, &mut layer.correction);
            }
            if rectangle
                && layer.settings["shape"]
                    .as_str()
                    .is_some_and(|s| s != "rectangle")
            {
                crate::editing::center_square(layer, stage);
            }
            if layer.visible
                && layer.opacity > 0
                && descriptor.defaults.get("native").is_some()
                && layer.settings["native"]
                    .as_bool()
                    .or(descriptor.defaults["native"].as_bool())
                    == Some(true)
            {
                if !panel_layer {
                    ui.colored_label(WARNING, i18n.t("native-fallback"))
                        .on_hover_text(i18n.t("program-eligibility"));
                } else if crate::audio::panel_rhythm(layer) {
                    ui.weak(i18n.t("rhythm-fullscreen"));
                    return;
                }
            }
        } else if layer.component_id().is_none() {
            ui.colored_label(WARNING, i18n.t("inspector-unavailable"));
        }
        animation::controls(ui, i18n, &mut layer.animation);
        ui.add_space(3.0);
        ui.separator();
        ui.label(
            RichText::new(i18n.t("inspector-transform"))
                .strong()
                .color(crate::theme::accent(ui)),
        );
        transforms(ui, i18n, layer, stage);
    });
    action
}

fn correction(ui: &mut Ui, i18n: &I18n, value: &mut pixel_core::ColorCorrection) {
    ui.separator();
    ui.collapsing(i18n.t("media-correction"), |ui| {
        for (key, channel, range, suffix) in [
            ("media-saturation", &mut value.saturation, 0..=200, "%"),
            ("media-brightness", &mut value.brightness, -100..=100, "%"),
            ("media-contrast", &mut value.contrast, 0..=200, "%"),
            ("media-hue", &mut value.hue, -180..=180, "°"),
        ] {
            let neutral = if *range.start() == 0 { 100 } else { 0 };
            reset_row(ui, i18n, key, channel, neutral, |ui, value| {
                slider(ui, value, range, suffix);
            });
        }
        if ui
            .add_enabled(
                !value.is_neutral(),
                egui::Button::new(i18n.t("media-reset")),
            )
            .clicked()
        {
            *value = Default::default();
        }
    });
}

pub(crate) fn alert_text(ui: &mut Ui, lang: &I18n, registry: &Registry, values: &mut Value) {
    text_style(ui, lang, registry, values, true);
}

pub(crate) fn text_style(
    ui: &mut Ui,
    lang: &I18n,
    registry: &Registry,
    values: &mut Value,
    alert: bool,
) {
    let Some(text) = registry.get("text") else {
        return;
    };
    let mut defaults = text.defaults.clone();
    if alert {
        defaults["scroll"] = true.into();
    }
    let include =
        |key: &str| !matches!(key, "input" | "path" | "text") && (!alert || key != "color");
    defaults.as_object_mut().unwrap().retain(|k, _| include(k));
    let desc = Descriptor {
        id: text.id,
        title: text.title,
        defaults,
        prepare: text.prepare,
        fields: text
            .fields
            .iter()
            .filter(|f| include(f.key))
            .map(|f| Field {
                key: f.key,
                title: f.title,
                kind: f.kind,
            })
            .collect(),
    };
    settings(ui, lang, registry, &desc, values);
}

pub(crate) fn settings(
    ui: &mut Ui,
    i18n: &I18n,
    registry: &Registry,
    descriptor: &Descriptor,
    values: &mut Value,
) {
    if descriptor.fields.is_empty() {
        return;
    }
    ui.separator();
    if !values.is_object() && !values.is_null() {
        ui.colored_label(WARNING, i18n.t("inspector-malformed"));
    } else {
        if matches!(descriptor.id, "text" | "clock") {
            for section in ["", "text-style", "text-motion"] {
                if !descriptor
                    .fields
                    .iter()
                    .any(|field| text_section(field.key) == section)
                {
                    continue;
                }
                let mut fields = |ui: &mut Ui| {
                    for field in &descriptor.fields {
                        if text_section(field.key) == section && text_visible(values, field.key) {
                            if field.key == "text" {
                                lettering::content(ui, i18n, registry, values);
                            } else {
                                edit_field(ui, i18n, descriptor, field, values);
                                if field.key == "path" {
                                    ui.weak(i18n.t("text-file-hint"));
                                }
                            }
                        }
                    }
                };
                if section.is_empty() {
                    fields(ui);
                } else {
                    egui::CollapsingHeader::new(i18n.t(section))
                        .id_salt(section)
                        .default_open(section == "text-style")
                        .show_unindented(ui, fields);
                }
            }
        } else {
            for field in &descriptor.fields {
                if descriptor.id == "countdown" && field.key == "hold" && values["yearly"] != true {
                    continue;
                }
                if descriptor.id == "progress" {
                    if field.key == "text" {
                        if values["timer"] == true {
                            continue;
                        }
                        let mut text = values["text"].as_str().unwrap_or_default().to_owned();
                        if let Some(token) = lettering::variable_picker(ui, i18n, registry) {
                            text = token;
                        }
                        if controls::label(
                            ui,
                            i18n,
                            &i18n.t(field.title),
                            descriptor.defaults[field.key] != text,
                        ) {
                            values["text"] = descriptor.defaults[field.key].clone();
                        } else {
                            lettering::variable_field(ui, i18n, registry, &mut text);
                            values["text"] = text.into();
                        }
                        continue;
                    }
                    if field.key == "track" && values["transparent"] == true {
                        continue;
                    }
                }
                if (descriptor.id != "solid" || shape_visible(values, field.key))
                    && (field.key != "hide_estimate"
                        || descriptor.id != "social"
                        || values["platform"].as_str().unwrap_or("YouTube") == "YouTube")
                    && (field.key != "freeze_ms" || values["freeze"] == true)
                    && !(descriptor.id == "media" && field.key == "path")
                    && !(descriptor.id == "social"
                        && field.key == "accent"
                        && values["custom"] != true)
                    && !(descriptor.id == "lamp"
                        && field.key == "kelvin"
                        && values["custom"] == true)
                    && !(descriptor.id == "alarm"
                        && field.key == "secondary"
                        && values["transparent"] == true)
                    && (descriptor.id != "fire"
                        || field.key != "density"
                        || values["transparent"] == true)
                    && (descriptor.id != crate::audio::ID
                        || crate::audio::field_visible(values, field.key))
                {
                    edit_field(ui, i18n, descriptor, field, values);
                }
            }
        }
    }
    if ui.small_button(i18n.t("inspector-defaults")).clicked() {
        if let (Some(settings), Some(defaults)) =
            (values.as_object_mut(), descriptor.defaults.as_object())
        {
            settings.extend(
                defaults
                    .iter()
                    .filter(|(k, _)| {
                        !matches!(
                            (descriptor.id, k.as_str()),
                            ("media", "path") | ("pixel-art", "clip")
                        )
                    })
                    .map(|(k, v)| (k.clone(), v.clone())),
            );
        } else {
            *values = descriptor.defaults.clone();
        }
    }
}

fn edit_field(
    ui: &mut Ui,
    i18n: &I18n,
    descriptor: &Descriptor,
    field: &Field,
    values: &mut Value,
) {
    let metric =
        (descriptor.id == "social" && field.key == "metric").then(|| social::field(field, values));
    let field = metric.as_ref().unwrap_or(field);
    let edit = ui.push_id(field.key, |ui| {
        let current = if (field.key == "transparent" && !values[field.key].is_boolean())
            || (field.key == "repeat" && descriptor.id == "text" && values[field.key].is_null())
        {
            &Value::Bool(false)
        } else {
            &values[field.key]
        };
        controls::setting(ui, i18n, field, current, &descriptor.defaults[field.key])
    });
    if let Some(value) = edit.inner {
        if descriptor.id == "lamp" && field.key == "color" {
            values["custom"] = true.into();
        }
        values[field.key] = value;
        if descriptor.id == "social" && field.key == "platform" {
            social::update_metric(values);
        }
    }
    if field.key == "pattern" {
        ui.weak(i18n.t("sources-clock-pattern-hint"));
    }
    if field.key == "font" && values["font"] == "tiny5" {
        ui.collapsing("Tiny5  (SIL Open Font License 1.1)", |ui| {
            egui::ScrollArea::vertical()
                .max_height(160.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(pixel_sources::TINY5_LICENSE)
                            .wrap()
                            .selectable(true),
                    );
                });
        });
    }
}

fn text_section(key: &str) -> &'static str {
    match key {
        "input" | "path" | "text" | "font" | "color" | "size" | "hour24" | "seconds" | "blink"
        | "transparent" | "format" | "language" | "pattern" => "",
        "scroll" | "ticker" | "direction" | "speed" | "gap" | "repeat" | "repeat_mode" => {
            "text-motion"
        }
        _ => "text-style",
    }
}

pub(crate) fn text_visible(values: &Value, key: &str) -> bool {
    match key {
        "pattern" => values["format"] == "custom",
        "language" => !matches!(values["format"].as_str(), None | Some("time" | "date")),
        "hour24" | "seconds" => matches!(values["format"].as_str(), None | Some("time")),
        "text" => values["input"] != "file",
        "path" => values["input"] == "file",
        "outline_color" => values["outline"].as_u64().unwrap_or(0) > 0,
        "shadow_size" | "shadow_x" | "shadow_y" | "shadow_color" => values["shadow"] == true,
        "direction" | "speed" | "repeat" | "gap" | "repeat_mode" => {
            (values["scroll"] == true || values["ticker"] == true)
                && (!matches!(key, "gap" | "repeat_mode") || values["repeat"] == true)
        }
        _ => true,
    }
}

fn shape_visible(values: &Value, key: &str) -> bool {
    if key == "stroke" {
        values["outline_only"] == true
    } else {
        text_visible(values, key)
    }
}

#[test]
fn shape_stroke_outline_and_shadow_controls_are_independent() {
    let mut values = serde_json::json!({"outline_only": true});
    assert!(shape_visible(&values, "stroke"));
    assert!(shape_visible(&values, "outline"));
    assert!(!shape_visible(&values, "outline_color"));
    assert!(!shape_visible(&values, "shadow_size"));
    values["outline_only"] = false.into();
    values["outline"] = 1.into();
    values["shadow"] = true.into();
    assert!(!shape_visible(&values, "stroke"));
    for key in [
        "outline_color",
        "shadow_color",
        "shadow_size",
        "shadow_x",
        "shadow_y",
    ] {
        assert!(shape_visible(&values, key));
    }
}

#[test]
fn clock_and_text_expose_the_same_style_section() {
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry).unwrap();
    let style = |id| {
        let source = registry.get(id).unwrap();
        source
            .fields
            .iter()
            .filter(|field| text_section(field.key) == "text-style")
            .map(|field| (field.key, field.title, &source.defaults[field.key]))
            .collect::<Vec<_>>()
    };
    assert_eq!(style("clock"), style("text"));
    for key in ["hour24", "seconds", "blink", "transparent"] {
        assert_eq!(text_section(key), "");
    }
}

#[test]
fn text_options_follow_the_active_style() {
    let clock = serde_json::json!({"format": "custom"});
    assert!(text_visible(&clock, "pattern") && text_visible(&clock, "language"));
    assert!(!text_visible(&clock, "seconds") && !text_visible(&clock, "hour24"));
    assert!(!text_visible(
        &serde_json::json!({"format": "time"}),
        "pattern"
    ));
    let mut values = serde_json::json!({"ticker": true});
    assert!(text_visible(&values, "direction"));
    for key in [
        "outline_color",
        "shadow_color",
        "shadow_size",
        "shadow_x",
        "shadow_y",
        "gap",
        "repeat_mode",
    ] {
        assert!(!text_visible(&values, key));
    }
    values["outline"] = 1.into();
    values["shadow"] = true.into();
    values["repeat"] = true.into();
    for key in [
        "outline_color",
        "shadow_color",
        "shadow_size",
        "shadow_x",
        "shadow_y",
        "gap",
        "repeat_mode",
    ] {
        assert!(text_visible(&values, key));
    }
}

pub fn row<R>(ui: &mut Ui, label: &str, widget: impl FnOnce(&mut Ui) -> R) -> R {
    if ui.available_width() < 218.0 {
        ui.weak(label);
        widget(ui)
    } else {
        ui.columns(2, |cols| {
            cols[0].horizontal_wrapped(|ui| ui.weak(label));
            widget(&mut cols[1])
        })
    }
}

fn drag<N: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut N,
    range: RangeInclusive<N>,
    suffix: &str,
) -> bool {
    let edit = DragValue::new(value)
        .speed(0.25)
        .range(range)
        .clamp_existing_to_range(false)
        .suffix(suffix);
    ui.add_sized([ui.available_width(), 23.0], edit).changed()
}

fn slider<N: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut N,
    range: RangeInclusive<N>,
    suffix: &str,
) -> bool {
    let width = ui.available_width();
    if width < 105.0 {
        return drag(ui, value, range, suffix);
    }
    ui.spacing_mut().slider_width = (width - 72.0).max(28.0);
    ui.add(
        Slider::new(value, range)
            .suffix(suffix)
            .clamping(egui::SliderClamping::Edits),
    )
    .changed()
}

fn paired(ui: &mut Ui, mut render: impl FnMut(&mut Ui, usize)) {
    if ui.available_width() < 166.0 {
        render(ui, 0);
        render(ui, 1);
    } else {
        ui.columns(2, |cols| {
            render(&mut cols[0], 0);
            render(&mut cols[1], 1);
        });
    }
}

pub(crate) fn clamp_crop(crop: &mut [u32; 4], size: (u32, u32)) {
    for (axis, limit) in [size.0, size.1].into_iter().enumerate() {
        let available = limit.saturating_sub(1);
        crop[axis] = crop[axis].min(available);
        crop[axis + 2] = crop[axis + 2].min(available - crop[axis]);
    }
}

fn reset_row<T: PartialEq>(
    ui: &mut Ui,
    lang: &I18n,
    key: &str,
    value: &mut T,
    default: T,
    draw: impl FnOnce(&mut Ui, &mut T),
) {
    controls::form_row(ui, lang, &lang.t(key), *value != default, |ui, reset| {
        if reset {
            *value = default;
        }
        draw(ui, value);
    });
}

pub(crate) fn opacity(ui: &mut Ui, i18n: &I18n, value: &mut u8) {
    reset_row(ui, i18n, "inspector-opacity", value, 100, |ui, value| {
        slider(ui, value, 0..=100, "%");
    });
}

pub(crate) fn reset(layer: &mut Layer) {
    layer.origin = [0; 2];
    layer.size = None;
    layer.angle = 0.0;
    layer.flip = [false; 2];
    layer.opacity = 100;
    layer.tempo = 100;
    layer.crop = [0; 4];
}

fn transforms(ui: &mut Ui, i18n: &I18n, layer: &mut Layer, stage: (u32, u32)) {
    let size = layer.size.unwrap_or(stage);
    let mut crop = layer.crop;
    clamp_crop(&mut crop, size);
    if validate_size(stage).is_err()
        || validate_size(size).is_err()
        || !layer.angle.is_finite()
        || layer.opacity > 100
        || !(1..=1000).contains(&layer.tempo)
        || crop != layer.crop
    {
        ui.colored_label(WARNING, i18n.t("inspector-invalid"));
        if crop != layer.crop && ui.button(i18n.t("inspector-clear-crop")).clicked() {
            layer.crop = [0; 4];
        }
        if ui.button(i18n.t("inspector-reset")).clicked() {
            reset(layer);
        }
        return;
    }

    paired(ui, |ui, i| {
        if controls::label(
            ui,
            i18n,
            &i18n.t(["inspector-position-x", "inspector-position-y"][i]),
            layer.origin[i] != 0,
        ) {
            layer.origin[i] = 0;
        }
        drag(ui, &mut layer.origin[i], i32::MIN..=i32::MAX, " px");
    });
    let mut dims = [size.0, size.1];
    paired(ui, |ui, i| {
        let default = [stage.0, stage.1][i];
        let reset = controls::label(
            ui,
            i18n,
            &i18n.t(["inspector-width", "inspector-height"][i]),
            dims[i] != default,
        );
        let max = (1_048_576 / dims[1 - i]).min(4096);
        if drag(ui, &mut dims[i], 1..=max, " px") || reset {
            if reset {
                dims[i] = default.min(max);
            }
            let size = (dims[0], dims[1]);
            layer.size = Some(size);
            clamp_crop(&mut layer.crop, size);
        }
    });
    ui.horizontal_wrapped(|ui| {
        if ui.small_button(i18n.t("inspector-center")).clicked() {
            layer.origin = [
                (stage.0 as i32 - dims[0] as i32).div_euclid(2),
                (stage.1 as i32 - dims[1] as i32).div_euclid(2),
            ];
        }
        if ui.small_button(i18n.t("inspector-stage-size")).clicked() {
            layer.size = None;
            dims = [stage.0, stage.1];
            clamp_crop(&mut layer.crop, stage);
        }
    });
    reset_row(
        ui,
        i18n,
        "inspector-angle",
        &mut layer.angle,
        0.,
        |ui, value| {
            ui.add_sized(
                [ui.available_width(), 23.0],
                DragValue::new(value)
                    .speed(0.5)
                    .max_decimals(2)
                    .suffix("°")
                    .range(-360.0..=360.0)
                    .clamp_existing_to_range(false),
            );
        },
    );
    opacity(ui, i18n, &mut layer.opacity);
    reset_row(
        ui,
        i18n,
        "inspector-tempo",
        &mut layer.tempo,
        100,
        |ui, value| {
            slider(ui, value, 1..=1000, "%");
        },
    );
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut layer.flip[0], i18n.t("inspector-flip-x"));
        ui.checkbox(&mut layer.flip[1], i18n.t("inspector-flip-y"));
    });
    egui::CollapsingHeader::new(i18n.t("inspector-crop"))
        .id_salt("crop")
        .default_open(layer.crop != [0; 4])
        .show_unindented(ui, |ui| {
            let names = [
                "inspector-left",
                "inspector-top",
                "inspector-right",
                "inspector-bottom",
            ];
            for offset in [0, 2] {
                paired(ui, |ui, i| {
                    let edge = offset + i;
                    let limit = dims[i].saturating_sub(1 + layer.crop[edge ^ 2]);
                    if controls::label(ui, i18n, &i18n.t(names[edge]), layer.crop[edge] != 0) {
                        layer.crop[edge] = 0;
                    }
                    drag(ui, &mut layer.crop[edge], 0..=limit, " px");
                });
            }
            if ui.small_button(i18n.t("inspector-clear-crop")).clicked() {
                layer.crop = [0; 4];
            }
        });
    if ui.small_button(i18n.t("inspector-reset")).clicked() {
        reset(layer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;
    use serde_json::json;

    #[test]
    fn resizing_reserves_one_visible_pixel_and_reset_preserves_source_data() {
        let mut layer = Layer::new("text", json!({"text": "Hello", "future": 42}));
        layer.origin = [-20, 17];
        layer.size = Some((16, 8));
        layer.crop = [14, 3, 1, 4];
        layer.visible = false;
        layer.flip = [true, false];
        layer.tempo = 175;
        clamp_crop(&mut layer.crop, (10, 6));
        assert_eq!(layer.crop, [9, 3, 0, 2]);
        clamp_crop(&mut layer.crop, (1, 1));
        assert_eq!(layer.crop, [0; 4]);
        reset(&mut layer);
        assert_eq!(
            layer,
            Layer {
                visible: false,
                ..Layer::new("text", json!({"text": "Hello", "future": 42}))
            }
        );
    }

    #[test]
    fn inspecting_narrow_and_wide_layers_preserves_unknown_and_invalid_settings() {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry).unwrap();
        pixel_football::register(&mut registry).unwrap();
        let lang = I18n::new(Language::Dutch);
        let context = egui::Context::default();
        let mut layers = vec![
            Layer::new("media", Value::Null),
            Layer::new(
                "text",
                json!({"size": 9999, "color": false, "direction": "future"}),
            ),
            Layer::new("solid", json!("unsupported")),
            Layer::new("missing", json!({"payload": 45})),
            Layer {
                size: Some((0, u32::MAX)),
                ..Layer::default()
            },
            Layer {
                crop: [u32::MAX; 4],
                ..Layer::default()
            },
            Layer {
                locked: true,
                tempo: 0,
                ..Layer::default()
            },
        ];
        layers.extend(
            registry
                .iter()
                .map(|d| Layer::new(d.id, d.defaults.clone())),
        );
        for width in [128.0, 310.0] {
            for layer in &mut layers {
                let original = layer.clone();
                let _ = context.run_ui(Default::default(), |ui| {
                    ui.set_width(width);
                    inspector(ui, &lang, &registry, layer, (64, 16), false);
                });
                assert_eq!(*layer, original);
            }
        }
    }
}
