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
    let string = || {
        current
            .as_str()
            .or_else(|| fallback.as_str())
            .unwrap_or_default()
    };
    if matches!(field.kind, Control::File | Control::Text) {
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
        } else if label(ui, i18n, &title, modified) {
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
        return changed.then_some(Value::String(value));
    }
    if matches!(field.kind, Control::Toggle) {
        let mut value = current
            .as_bool()
            .or_else(|| fallback.as_bool())
            .unwrap_or(false);
        return ui
            .horizontal(|ui| {
                let reset = picker::reset(ui, i18n, modified);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                let changed = ui.checkbox(&mut value, title.as_str()).changed();
                if reset {
                    Some(fallback.clone())
                } else {
                    changed.then_some(Value::Bool(value))
                }
            })
            .inner;
    }
    form_row(ui, i18n, &title, modified, |ui, reset| {
        if reset {
            return Some(fallback.clone());
        }
        match field.kind {
            Control::File | Control::Text | Control::Toggle => unreachable!(),
            Control::Color => {
                let default = pixel_sources::color(fallback, [0; 3]);
                let mut rgb = pixel_sources::color(current, default);
                color::edit(ui, i18n, &mut rgb).then(|| Value::from(rgb.to_vec()))
            }
            Control::Indexed(choices) | Control::Numbered(_, choices) => {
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
                let changed = if matches!(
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
                };
                changed.then(|| Value::from(value))
            }
            Control::Choice(choices) => {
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
    })
}

pub(super) fn form_row<R>(
    ui: &mut Ui,
    lang: &I18n,
    title: &str,
    modified: bool,
    draw: impl FnOnce(&mut Ui, bool) -> R,
) -> R {
    let width = ui.available_width();
    if width < 300. {
        let reset = label(ui, lang, title, modified);
        return draw(ui, reset);
    }
    ui.horizontal_top(|ui| {
        let reset = ui
            .vertical(|ui| {
                ui.set_width((width * 0.4).min(260.));
                label(ui, lang, title, modified)
            })
            .inner;
        ui.vertical(|ui| draw(ui, reset)).inner
    })
    .inner
}

pub(super) fn label(ui: &mut Ui, lang: &I18n, title: &str, enabled: bool) -> bool {
    ui.horizontal(|ui| {
        let reset = picker::reset(ui, lang, enabled);
        ui.add(egui::Label::new(egui::RichText::new(title).weak()).wrap());
        reset
    })
    .inner
}

#[test]
fn reset_stays_on_the_label_when_the_value_moves_below_it() {
    let ctx = egui::Context::default();
    let lang = I18n::new(Default::default());
    for width in [128., 520.] {
        let frame = |events| {
            let mut clicked = false;
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(width);
                    form_row(ui, &lang, "Letter spacing", true, |ui, reset| {
                        clicked |= reset;
                        let origin = ui.next_widget_position();
                        if width < 300. {
                            assert!(origin.x < 1. && origin.y >= 18.);
                        } else {
                            assert!(origin.x > 150. && origin.y < 1.);
                        }
                        ui.label("1");
                    });
                },
            );
            clicked
        };
        let pos = egui::pos2(10., 9.);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        assert!(!frame(vec![]));
        assert!(!frame(vec![egui::Event::PointerMoved(pos), button(true)]));
        assert!(frame(vec![button(false)]));
    }
}
