use super::{I18n, color, direction, drag, lettering, picker};
use eframe::egui::{self, ComboBox, TextEdit, Ui};
use pixel_core::{Control, Field};
use serde_json::Value;
use std::path::Path;
pub(crate) fn setting(
    ui: &mut Ui,
    i18n: &I18n,
    field: &Field,
    current: &Value,
    fallback: &Value,
) -> Option<Value> {
    let title = i18n.t(field.title);
    let modified = !current.is_null() && current != fallback;
    let heading = |ui: &mut Ui| label(ui, i18n, &title, modified);
    let string = || {
        current
            .as_str()
            .or_else(|| fallback.as_str())
            .unwrap_or_default()
    };
    match field.kind {
        Control::File | Control::Text => {
            let mut value = string().to_owned();
            let mut changed = false;
            let is_file = matches!(field.kind, Control::File);
            if is_file {
                ui.horizontal_wrapped(|ui| {
                    ui.weak(&title);
                    if ui.button(i18n.t("inspector-browse")).clicked() {
                        let mut dialog = rfd::FileDialog::new().set_title(&title);
                        if field.title == "text-file" {
                            dialog = dialog.add_filter(&title, &["txt"]);
                        }
                        if let Some(parent) = Path::new(&value).parent().filter(|p| p.is_dir()) {
                            dialog = dialog.set_directory(parent);
                        }
                        if let Some(path) = dialog.pick_file() {
                            value = path.to_string_lossy().into_owned();
                            changed = true;
                        }
                    }
                });
            } else if heading(ui) {
                return Some(fallback.clone());
            }
            let mut text = TextEdit::singleline(&mut value).desired_width(f32::INFINITY);
            if is_file {
                text = text.hint_text(i18n.t("inspector-path"));
            }
            let response = ui.add(text);
            changed |= response.changed();
            if is_file && !value.is_empty() {
                response.on_hover_text(&value);
            }
            changed.then_some(Value::String(value))
        }
        Control::Color => {
            if heading(ui) {
                return Some(fallback.clone());
            }
            let default = pixel_sources::color(fallback, [0; 3]);
            let mut rgb = pixel_sources::color(current, default);
            color::edit(ui, i18n, &mut rgb).then(|| Value::from(rgb.to_vec()))
        }
        Control::Toggle => {
            let mut value = current
                .as_bool()
                .or_else(|| fallback.as_bool())
                .unwrap_or(false);
            ui.horizontal_wrapped(|ui| {
                let changed = ui.checkbox(&mut value, title.as_str()).changed();
                if picker::reset(ui, i18n, modified) {
                    Some(fallback.clone())
                } else {
                    changed.then_some(Value::Bool(value))
                }
            })
            .inner
        }
        Control::Indexed(choices) | Control::Numbered(_, choices) => {
            if heading(ui) {
                return Some(fallback.clone());
            }
            let first = if let Control::Numbered(n, _) = field.kind {
                n
            } else {
                0
            };
            let selected = current
                .as_u64()
                .or_else(|| fallback.as_u64())
                .unwrap_or_default();
            let mut index = usize::try_from(selected).unwrap_or(usize::MAX);
            picker::numbered(ui, i18n, &mut index, first, choices).then(|| Value::from(index))
        }
        Control::Number(a, b) => {
            let (min, max) = (a.min(b), a.max(b));
            let mut value = current
                .as_i64()
                .or_else(|| fallback.as_i64())
                .unwrap_or(min)
                .clamp(min, max);
            let mut reset = false;
            let changed = ui.columns(2, |cols| {
                reset = heading(&mut cols[0]);
                let ui = &mut cols[1];
                if matches!(
                    field.key,
                    "size"
                        | "score_size"
                        | "clock_size"
                        | "banner_size"
                        | "letter_spacing"
                        | "outline"
                        | "shadow_size"
                        | "shadow_x"
                        | "shadow_y"
                        | "stroke"
                ) {
                    let mut changed = false;
                    let count = (max - min + 1) as usize;
                    if let Some(i) = picker::stepper(
                        ui,
                        i18n,
                        Some((value - min) as usize),
                        count,
                        |ui, width| {
                            changed = ui
                                .add_sized(
                                    [width, 23.],
                                    egui::DragValue::new(&mut value)
                                        .range(min..=max)
                                        .speed(0.15),
                                )
                                .changed();
                        },
                    ) {
                        value = min + i as i64;
                        changed = true;
                    }
                    changed
                } else {
                    drag(ui, &mut value, min..=max, "")
                }
            });
            if reset {
                Some(fallback.clone())
            } else {
                changed.then(|| Value::from(value))
            }
        }
        Control::Choice(choices) => {
            if heading(ui) {
                return Some(fallback.clone());
            }
            let selected = string();
            if field.key == "font" {
                return lettering::picker(ui, i18n, selected, choices);
            }
            if field.key == "direction" && choices.len() == 16 {
                return direction::edit(ui, i18n, selected, choices).map(Value::from);
            }
            let index = choices.iter().position(|(id, _)| *id == selected);
            let key = index.map_or("inspector-select", |i| choices[i].1);
            let mut change = None;
            if let Some(i) = picker::stepper(ui, i18n, index, choices.len(), |ui, width| {
                ComboBox::from_id_salt("choice")
                    .width(width)
                    .selected_text(i18n.t(key))
                    .truncate()
                    .show_ui(ui, |ui| {
                        for &(id, key) in choices {
                            if ui.selectable_label(id == selected, i18n.t(key)).clicked() {
                                change = Some(Value::from(id));
                            }
                        }
                    });
            }) {
                change = Some(Value::from(choices[i].0));
            }
            change
        }
    }
}

pub(super) fn label(ui: &mut Ui, lang: &I18n, title: &str, enabled: bool) -> bool {
    ui.horizontal(|ui| {
        let reset = picker::reset(ui, lang, enabled);
        ui.add(egui::Label::new(egui::RichText::new(title).weak()).truncate())
            .on_hover_text(title);
        reset
    })
    .inner
}
