use crate::i18n::I18n;
use eframe::egui::{self, ComboBox, Sense, Ui, Vec2};
use std::f32::consts::FRAC_PI_8;

fn sector(offset: Vec2, radius: f32) -> Option<usize> {
    if !(radius * 0.18..=radius).contains(&offset.length()) {
        return None;
    }
    let angle = (-offset.y).atan2(offset.x);
    Some(((angle / FRAC_PI_8).round() as i32).rem_euclid(16) as usize)
}

pub(super) fn edit<'a>(
    ui: &mut Ui,
    lang: &I18n,
    selected: &str,
    choices: &'a [(&str, &str)],
) -> Option<&'a str> {
    let mut change = None;
    let size = ui.available_width().min(158.);
    let (area, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), size),
        Sense::click_and_drag(),
    );
    let center = area.center();
    let radius = size * 0.5;
    let pointer = response
        .interact_pointer_pos()
        .or_else(|| response.hover_pos());
    let hovered = pointer.and_then(|pos| sector(pos - center, radius));
    if let Some(index) = hovered {
        if response.clicked() || response.dragged() {
            change = Some(choices[index].0);
        }
        response.on_hover_text(lang.t(choices[index].1));
    }
    let selected = change.unwrap_or(selected);
    let painter = ui.painter();
    let accent = crate::theme::accent(ui);
    painter.circle_filled(center, radius, ui.visuals().extreme_bg_color);
    painter.circle_stroke(
        center,
        radius * 0.82,
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    for (index, &(id, _)) in choices.iter().enumerate() {
        let unit = Vec2::angled(-(index as f32) * FRAC_PI_8);
        let point = center + unit * (radius * 0.82);
        if id == selected {
            painter.arrow(center, unit * (radius * 0.62), (2.5, accent));
            painter.circle_filled(point, 6., accent);
        } else {
            let r = if index % 4 == 0 { 4.5 } else { 3. };
            painter.circle_filled(point, r, ui.visuals().weak_text_color());
        }
        if hovered == Some(index) {
            painter.circle_stroke(point, 9., (1.5, ui.visuals().text_color()));
        }
    }
    let key = choices
        .iter()
        .find(|&&(id, _)| id == selected)
        .map_or("inspector-select", |&(_, key)| key);
    let current = choices.iter().position(|(id, _)| *id == selected);
    if let Some(i) = super::picker::stepper(ui, lang, current, choices.len(), |ui, width| {
        ComboBox::from_id_salt("choice")
            .width(width)
            .selected_text(lang.t(key))
            .truncate()
            .show_ui(ui, |ui| {
                for &(id, key) in choices {
                    if ui.selectable_label(id == selected, lang.t(key)).clicked() {
                        change = Some(id);
                    }
                }
            });
    }) {
        change = Some(choices[i].0);
    }
    change
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_core::{Control, Registry};

    #[test]
    fn compass_matches_text_angles_and_ignores_center_and_corners() {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry).unwrap();
        let text = registry.get("text").unwrap();
        let field = text.fields.iter().find(|f| f.key == "direction").unwrap();
        let Control::Choice(choices) = field.kind else {
            panic!()
        };
        assert_eq!(choices.len(), 16);
        let directions = [
            "right",
            "right-up",
            "up-right",
            "up-steep-right",
            "up",
            "up-steep-left",
            "up-left",
            "left-up",
            "left",
            "left-down",
            "down-left",
            "down-steep-left",
            "down",
            "down-steep-right",
            "down-right",
            "right-down",
        ];
        for (index, id) in directions.into_iter().enumerate() {
            for delta in [-11., 0., 11.] {
                let angle = (index as f32 * 22.5 + delta).to_radians();
                let offset = egui::vec2(angle.cos(), -angle.sin()) * 50.;
                assert_eq!(choices[sector(offset, 70.).unwrap()].0, id);
            }
        }
        assert_eq!(sector(Vec2::ZERO, 70.), None);
        assert_eq!(sector(Vec2::splat(60.), 70.), None);
        let ctx = egui::Context::default();
        let lang = I18n::new(Default::default());
        let frame = |events| {
            let mut change = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(200.);
                    change = edit(ui, &lang, "future", choices);
                },
            );
            change
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(100., 20.),
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        assert_eq!(frame(vec![]), None);
        frame(vec![
            egui::Event::PointerMoved(egui::pos2(100., 20.)),
            button(true),
        ]);
        assert_eq!(frame(vec![button(false)]), Some("up"));
    }
}
