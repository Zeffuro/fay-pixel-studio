use eframe::egui::{self, Rect, Stroke, StrokeKind, Ui, vec2};

pub fn icon() -> egui::IconData {
    let image = image::load_from_memory(include_bytes!("../assets/studio.ico"))
        .expect("Bundled Fay icon")
        .into_rgba8();
    egui::IconData {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    }
}

#[derive(Clone, Copy)]
pub enum Action {
    Up,
    Down,
    Copy,
    Remove,
}

impl Action {
    pub fn button(self, ui: &mut Ui, width: f32, enabled: bool, label: &str) -> bool {
        let response = ui
            .add_enabled(enabled, egui::Button::new("").min_size(vec2(width, 25.)))
            .on_hover_text(label);
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
        let color = match (enabled, response.hovered(), self) {
            (false, _, _) => ui.visuals().weak_text_color().gamma_multiply(0.55),
            (_, true, Self::Remove) => egui::Color32::LIGHT_RED,
            (_, true, _) => crate::theme::accent(ui),
            _ => ui.visuals().text_color(),
        };
        let p = ui.painter_at(response.rect);
        let at = |x, y| response.rect.center() + vec2(x, y);
        let stroke = Stroke::new(1.5, color);
        let line = |a, b| p.line_segment([a, b], stroke);
        match self {
            Self::Up | Self::Down => {
                let d = if matches!(self, Self::Up) { -1. } else { 1. };
                line(at(0., -5.), at(0., 5.));
                line(at(-5., 0.), at(0., 5. * d));
                line(at(5., 0.), at(0., 5. * d));
            }
            Self::Copy => {
                p.rect_stroke(
                    Rect::from_min_max(at(-2., -2.), at(6., 6.)),
                    1.,
                    stroke,
                    StrokeKind::Middle,
                );
                line(at(-6., 2.), at(-6., -6.));
                line(at(-6., -6.), at(2., -6.));
                line(at(2., -6.), at(2., -4.));
                line(at(-6., 2.), at(-4., 2.));
            }
            Self::Remove => {
                p.rect_stroke(
                    Rect::from_min_max(at(-4., -2.), at(4., 6.)),
                    1.,
                    stroke,
                    StrokeKind::Middle,
                );
                line(at(-6., -3.), at(6., -3.));
                line(at(-2., -5.), at(2., -5.));
                for x in [-1.5, 1.5] {
                    line(at(x, 0.), at(x, 3.));
                }
            }
        }
        response.clicked()
    }
}

pub fn lock_button(ui: &mut Ui, locked: &mut bool, label: &str) {
    let response = ui
        .add_sized([24., 25.], egui::Button::selectable(*locked, ""))
        .on_hover_text(label);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    if response.clicked() {
        *locked = !*locked;
    }
    let painter = ui.painter_at(response.rect);
    let at = |x, y| response.rect.center() + vec2(x, y);
    let color = if *locked || response.hovered() {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let stroke = Stroke::new(1.5, color);
    painter.rect_stroke(
        Rect::from_min_max(at(-5., -1.), at(5., 6.)),
        1.5,
        stroke,
        StrokeKind::Middle,
    );
    painter.line_segment([at(0., 2.), at(0., 3.5)], stroke);
    let dx = if *locked { 0. } else { 1.5 };
    painter.add(egui::Shape::line(
        vec![
            at(-3., -1.),
            at(-3., -4. - dx),
            at(-1.5, -6. - dx),
            at(1.5, -6. - dx),
            at(3., -4. - dx),
            at(3., -1. - dx * 2.),
        ],
        stroke,
    ));
}

#[test]
fn original_fay_icon_loads() {
    let icon = icon();
    assert_eq!((icon.width, icon.height), (64, 64));
    assert_eq!(icon.rgba.len(), 64 * 64 * 4);
}
