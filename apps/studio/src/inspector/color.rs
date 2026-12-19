use crate::i18n::I18n;
use eframe::egui::{self, Color32, Mesh, Rect, Sense, Ui, ecolor::Hsva, vec2};

pub(crate) fn edit(ui: &mut Ui, lang: &I18n, rgb: &mut [u8; 3]) -> bool {
    let old = *rgb;
    let [r, g, b] = old;
    let fill = Color32::from_rgb(r, g, b);
    let ink = if egui::Rgba::from(fill).intensity() > 0.18 {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    let label = egui::RichText::new(format!("#{r:02X}{g:02X}{b:02X}"))
        .monospace()
        .color(ink);
    let button = ui.add_sized(
        [ui.available_width(), 25.],
        egui::Button::new(label).fill(fill),
    );
    egui::Popup::from_toggle_button_response(&button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(240.);
            picker(ui, lang, rgb);
        });
    *rgb != old
}

fn picker(ui: &mut Ui, lang: &I18n, rgb: &mut [u8; 3]) {
    // Preserve the hue when black or grey has no recoverable hue.
    let id = ui.make_persistent_id("hsv");
    let mut hsv = ui
        .data_mut(|data| data.get_temp::<Hsva>(id))
        .filter(|&value| channels(value) == *rgb)
        .unwrap_or_else(|| Hsva::from_rgb(rgb.map(|v| f32::from(v) / 255.)));
    spectrum(ui, &mut hsv);
    *rgb = channels(hsv);
    ui.data_mut(|data| data.insert_temp(id, hsv));

    ui.horizontal(|ui| {
        ui.label("HEX");
        hex_editor(ui, lang, rgb);
        let [r, g, b] = *rgb;
        egui::color_picker::show_color(
            ui,
            Color32::from_rgb(r, g, b),
            vec2(ui.available_width(), ui.spacing().interact_size.y),
        );
    });
    let colors = [
        Color32::LIGHT_RED,
        Color32::LIGHT_GREEN,
        Color32::LIGHT_BLUE,
    ];
    for (n, channel) in rgb.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.colored_label(colors[n], ["R", "G", "B"][n]);
            super::slider(ui, channel, 0..=255, "");
        });
    }
}

fn channels(hsv: Hsva) -> [u8; 3] {
    hsv.to_rgb().map(|value| (value * 255.).round() as u8)
}

fn hue(h: f32) -> Color32 {
    let [r, g, b] = channels(Hsva {
        h,
        s: 1.,
        v: 1.,
        a: 1.,
    });
    Color32::from_rgb(r, g, b)
}

fn gradient(ui: &Ui, rect: Rect, colors: [Color32; 4]) {
    let mut mesh = Mesh::default();
    for (pos, color) in [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ]
    .into_iter()
    .zip(colors)
    {
        mesh.colored_vertex(pos, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(2, 3, 0);
    ui.painter().add(mesh);
}

fn spectrum(ui: &mut Ui, hsv: &mut Hsva) {
    let width = ui.available_width();
    let (sv, response) = ui.allocate_exact_size(vec2(width, 152.), Sense::click_and_drag());
    if let Some(pos) = response.interact_pointer_pos() {
        hsv.s = egui::remap_clamp(pos.x, sv.x_range(), 0.0..=1.);
        hsv.v = egui::remap_clamp(pos.y, sv.y_range(), 1.0..=0.);
    }
    let (bar, response) = ui.allocate_exact_size(vec2(width, 19.), Sense::click_and_drag());
    if let Some(pos) = response.interact_pointer_pos() {
        hsv.h = egui::remap_clamp(pos.x, bar.x_range(), 0.0..=1.);
    }
    let color = hue(hsv.h);
    gradient(ui, sv, [Color32::WHITE, color, color, Color32::WHITE]);
    gradient(
        ui,
        sv,
        [
            Color32::TRANSPARENT,
            Color32::TRANSPARENT,
            Color32::BLACK,
            Color32::BLACK,
        ],
    );
    for n in 0..6 {
        let start = n as f32 / 6.;
        let end = (n + 1) as f32 / 6.;
        let segment = Rect::from_min_max(
            bar.lerp_inside(vec2(start, 0.)),
            bar.lerp_inside(vec2(end, 1.)),
        );
        gradient(ui, segment, [hue(start), hue(end), hue(end), hue(start)]);
    }
    for point in [
        sv.lerp_inside(vec2(hsv.s, 1. - hsv.v)),
        bar.lerp_inside(vec2(hsv.h, 0.5)),
    ] {
        ui.painter().circle_stroke(point, 5., (3., Color32::BLACK));
        ui.painter().circle_stroke(point, 5., (1.5, Color32::WHITE));
    }
}

fn hex_editor(ui: &mut Ui, lang: &I18n, rgb: &mut [u8; 3]) {
    let id = ui.make_persistent_id("hex");
    let mut draft = ui
        .data_mut(|data| data.remove_temp::<([u8; 3], String)>(id))
        .filter(|(source, _)| source == rgb)
        .map(|(_, text)| text)
        .unwrap_or_else(|| format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]));
    let response = ui.add(
        egui::TextEdit::singleline(&mut draft)
            .id(id)
            .font(egui::TextStyle::Monospace)
            .desired_width(76.),
    );
    let text = draft.trim();
    if let Some(value) = crate::theme::hex_rgb(text) {
        if response.lost_focus() || (response.changed() && text.len() >= 6) {
            *rgb = value;
        }
    } else {
        ui.painter().hline(
            response.rect.x_range(),
            response.rect.bottom(),
            (1., ui.visuals().error_fg_color),
        );
    }
    if response.has_focus() {
        ui.data_mut(|data| data.insert_temp(id, (*rgb, draft)));
    }
    response.on_hover_text(lang.t("theme-hex"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers, RawInput};

    #[test]
    fn hue_chosen_while_black_survives_until_saturation_and_value_change() {
        let ctx = egui::Context::default();
        let lang = I18n::new(Default::default());
        let mut rgb = [0; 3];
        let mut frame = |events| {
            let _ = ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(240.);
                    ui.spacing_mut().item_spacing.y = 4.;
                    picker(ui, &lang, &mut rgb);
                },
            );
            rgb
        };
        frame(vec![]);
        let mut click = |pos| {
            let button = |pressed| Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: Modifiers::NONE,
            };
            frame(vec![Event::PointerMoved(pos), button(true)]);
            frame(vec![button(false)])
        };
        assert_eq!(click(egui::pos2(80., 165.)), [0; 3]);
        assert_eq!(click(egui::pos2(120., 76.)), [64, 128, 64]);
    }
    #[test]
    fn hex_drafts_commit_only_when_complete_and_yield_to_external_changes() {
        let ctx = egui::Context::default();
        let lang = I18n::new(Default::default());
        let mut rgb = [1, 2, 3];
        let key = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let replace = |text: &str| vec![key(Key::A, Modifiers::COMMAND), Event::Text(text.into())];
        let frame = |rgb: &mut [u8; 3], events| {
            let _ = ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.memory_mut(|m| m.request_focus(ui.make_persistent_id("hex")));
                    hex_editor(ui, &lang, rgb);
                },
            );
            *rgb
        };
        frame(&mut rgb, vec![]);
        assert_eq!(frame(&mut rgb, replace("#aBc")), [1, 2, 3]);
        assert_eq!(
            frame(&mut rgb, vec![Event::Text("001".into())]),
            [171, 192, 1]
        );
        let enter = || vec![key(Key::Enter, Modifiers::NONE)];
        frame(&mut rgb, replace("#abc"));
        assert_eq!(frame(&mut rgb, enter()), [170, 187, 204]);
        frame(&mut rgb, replace("#zz0000"));
        assert_eq!(frame(&mut rgb, enter()), [170, 187, 204]);
        frame(&mut rgb, replace("#123"));
        rgb = [9, 8, 7];
        assert_eq!(frame(&mut rgb, enter()), [9, 8, 7]);
    }
}
