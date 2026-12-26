use super::{DragValue, I18n, Ui, drag, edit_color, egui, opacity, paired, row};
use pixel_core::{Animation, Keyframe};

pub(super) fn controls(ui: &mut Ui, lang: &I18n, animation: &mut Animation) {
    egui::CollapsingHeader::new(format!(
        "{} ({})",
        lang.t("scene-keyframes"),
        animation.keys.len()
    ))
    .id_salt("keyframes")
    .show_unindented(ui, |ui| {
        ui.weak(lang.t("scene-keyframe-hint"));
        let id = ui.make_persistent_id("active-key");
        let mut selected = ui
            .data(|d| d.get_temp::<usize>(id))
            .unwrap_or_default()
            .min(animation.keys.len().saturating_sub(1));
        let keys = &mut animation.keys;
        ui.horizontal_wrapped(|ui| {
            let can_add = keys.len() < Animation::MAX_KEYS
                && keys.last().is_none_or(|k| k.ms < Animation::MAX_MS);
            if ui
                .add_enabled(can_add, egui::Button::new(lang.t("scene-keyframe-add")))
                .clicked()
            {
                let key = keys.last().map_or_else(Keyframe::default, |k| Keyframe {
                    ms: (k.ms + 1000).min(Animation::MAX_MS),
                    ..*k
                });
                selected = keys.len();
                keys.push(key);
            }
            if !keys.is_empty() && ui.button(lang.t("remove")).clicked() {
                keys.remove(selected);
                selected = selected.min(keys.len().saturating_sub(1));
                if keys.is_empty() {
                    animation.repeat = false;
                }
            }
        });
        if keys.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("key")
                .selected_text(format!("{} · {} ms", selected + 1, keys[selected].ms))
                .show_ui(ui, |ui| {
                    for (i, key) in keys.iter().enumerate() {
                        ui.selectable_value(&mut selected, i, format!("{} · {} ms", i + 1, key.ms));
                    }
                });
            ui.checkbox(&mut animation.repeat, lang.t("repeat"));
        });
        ui.data_mut(|d| d.insert_temp(id, selected));
        let min = selected.checked_sub(1).map_or(0, |i| keys[i].ms + 1);
        let max = keys
            .get(selected + 1)
            .map_or(Animation::MAX_MS, |k| k.ms - 1);
        let key = &mut keys[selected];
        row(ui, &lang.t("scene-keyframe-time"), |ui| {
            ui.add(
                DragValue::new(&mut key.ms)
                    .speed(5.)
                    .range(min..=max)
                    .suffix(" ms"),
            );
        });
        paired(ui, |ui, i| {
            ui.weak(lang.t(["inspector-position-x", "inspector-position-y"][i]));
            drag(ui, &mut key.offset[i], -8192..=8192, " px");
        });
        row(ui, &lang.t("inspector-angle"), |ui| {
            ui.add(
                DragValue::new(&mut key.rotation)
                    .range(-36000.0..=36000.)
                    .suffix("°"),
            );
        });
        opacity(ui, lang, &mut key.opacity);
        let mut color = key.color.is_some();
        if ui
            .checkbox(&mut color, lang.t("scene-keyframe-color"))
            .changed()
        {
            key.color = color.then_some([255; 3]);
        }
        if let Some(rgb) = key.color.as_mut() {
            edit_color(ui, lang, rgb);
        }
    });
}
