use crate::i18n::I18n;
use eframe::egui::{self, Ui, vec2};

pub(crate) fn arrow(ui: &mut Ui, direction: f32, hint: &str) -> bool {
    let response = ui
        .add_sized([24., 24.], egui::Button::new("").corner_radius(3))
        .on_hover_text(hint);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), hint));
    let center = response.rect.center();
    let side = vec2(2.2 * direction, 0.);
    let dy = vec2(0., 4.3);
    ui.painter().add(egui::Shape::line(
        vec![center - side - dy, center + side, center - side + dy],
        ui.style().interact(&response).fg_stroke,
    ));
    response.clicked()
}

pub(crate) fn indexed(ui: &mut Ui, lang: &I18n, value: &mut usize, keys: &[&str]) -> bool {
    numbered(ui, lang, value, 0, keys)
}

pub(super) fn numbered(
    ui: &mut Ui,
    lang: &I18n,
    value: &mut usize,
    first: usize,
    keys: &[&str],
) -> bool {
    if keys.is_empty() {
        return false;
    }
    let previous = *value;
    let range = first..first + keys.len();
    let current = range.contains(value).then(|| *value - first);
    if let Some(index) = stepper(ui, lang, current, keys.len(), |ui, width| {
        let name = |index: usize| format!("{}  {}", index, lang.t(keys[index - first]));
        let selected = if range.contains(value) {
            name(*value)
        } else {
            lang.t("inspector-select")
        };
        egui::ComboBox::from_id_salt("indexed")
            .width(width)
            .selected_text(selected)
            .truncate()
            .show_ui(ui, |ui| {
                for i in range {
                    ui.selectable_value(value, i, name(i));
                }
            });
    }) {
        *value = first + index;
    }
    *value != previous
}

pub(crate) fn stepper(
    ui: &mut Ui,
    lang: &I18n,
    index: Option<usize>,
    count: usize,
    draw: impl FnOnce(&mut Ui, f32),
) -> Option<usize> {
    let width = ui.available_width();
    let prev = lang.t("previous-option");
    let next = lang.t("next-option");
    let (prev, next) = if width < 136. {
        draw(ui, width);
        ui.horizontal(|ui| (arrow(ui, -1., &prev), arrow(ui, 1., &next)))
            .inner
    } else {
        ui.horizontal(|ui| {
            let width = width - 48. - ui.spacing().item_spacing.x * 2.;
            let prev = arrow(ui, -1., &prev);
            ui.allocate_ui(vec2(width, 24.), |ui| draw(ui, width));
            (prev, arrow(ui, 1., &next))
        })
        .inner
    };
    if count == 0 {
        None
    } else if prev {
        Some(index.unwrap_or(0).checked_sub(1).unwrap_or(count - 1))
    } else if next {
        Some(index.map_or(0, |i| (i + 1) % count))
    } else {
        None
    }
}

pub(super) fn reset(ui: &mut Ui, lang: &I18n, enabled: bool) -> bool {
    let hint = lang.t("theme-reset");
    let r = ui
        .add_enabled(
            enabled,
            egui::Button::new("")
                .corner_radius(3)
                .small()
                .min_size(vec2(19., 18.)),
        )
        .on_hover_text(&hint);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, &hint));
    let c = r.rect.center();
    let stroke = egui::Stroke::new(
        1.35,
        if enabled {
            ui.style().interact(&r).fg_stroke.color
        } else {
            ui.visuals().weak_text_color().gamma_multiply(0.55)
        },
    );
    let path = (0..23)
        .map(|i| c + egui::Vec2::angled(3.35 + i as f32 * 0.235) * 4.8)
        .collect();
    ui.painter().add(egui::Shape::line(path, stroke));
    ui.painter().add(egui::Shape::line(
        vec![
            c + vec2(-5.4, -5.),
            c + vec2(-4.9, 0.),
            c + vec2(-0.4, -1.7),
        ],
        stroke,
    ));
    r.clicked()
}

#[test]
fn clock_arrows_wrap_around_one_based_firmware_ids() {
    let ctx = egui::Context::default();
    let lang = I18n::new(Default::default());
    let mut value = 1;
    let mut frame = |events| {
        let _ = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_width(280.);
                numbered(ui, &lang, &mut value, 1, &["face-mascot"; 8]);
            },
        );
        value
    };
    assert_eq!(frame(vec![]), 1);
    for (x, expected) in [(12., 8), (268., 1), (268., 2)] {
        let pos = egui::pos2(x, 12.);
        let press = |pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(pos), press(true)]);
        assert_eq!(frame(vec![press(false)]), expected);
    }
}
