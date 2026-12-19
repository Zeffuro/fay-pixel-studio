use super::led::{Leds, Spacing, mini_size};
use crate::INK;
use eframe::egui::{self, Color32, Rect, TextureHandle, Ui, pos2, vec2};
use pixel_show::playback::Snapshot;
use std::sync::Arc;

#[derive(Default)]
pub struct Monitor {
    leds: Leds,
    texture: Option<TextureHandle>,
    pixels: Arc<Vec<[u8; 3]>>,
}

impl Monitor {
    pub fn size(&self, width: f32, size: (u32, u32), leds: bool) -> egui::Vec2 {
        if leds {
            return mini_size(size, vec2((width * 0.22).clamp(128., 192.), 64.))
                .max(vec2(36., 36.));
        }
        let (w, h) = size;
        let width = (width * 0.13)
            .clamp(96., 144.)
            .min((36. * w as f32 / h.max(1) as f32).max(36.));
        vec2(width, 36.)
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        size: egui::Vec2,
        style: Option<Spacing>,
    ) -> egui::Response {
        let (area, response) = ui.allocate_exact_size(size, egui::Sense::click());
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 3., INK);
        let (w, h) = snapshot.size;
        if snapshot.playing && w > 0 && h > 0 && snapshot.frame.len() == (w * h) as usize {
            let dims = vec2(w as f32, h as f32);
            let pitch = (area.size() / dims).min_elem();
            let rect = Rect::from_center_size(area.center(), dims * pitch);
            if let Some(spacing) = style
                && pitch * ui.pixels_per_point() >= 2.
            {
                self.leds.spacing = spacing;
                self.leds.draw(&painter, rect, w as usize, &snapshot.frame);
                return response;
            }
            if !Arc::ptr_eq(&self.pixels, &snapshot.frame) {
                let image = egui::ColorImage::from_rgb(
                    [w as usize, h as usize],
                    snapshot.frame.as_flattened(),
                );
                if let Some(texture) = &mut self.texture {
                    texture.set(image, egui::TextureOptions::NEAREST);
                } else {
                    self.texture = Some(ui.ctx().load_texture(
                        "output monitor",
                        image,
                        egui::TextureOptions::NEAREST,
                    ));
                }
                self.pixels = snapshot.frame.clone();
            }
            if let Some(texture) = &self.texture {
                painter.image(
                    texture.id(),
                    rect,
                    Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                    Color32::WHITE,
                );
            }
        }
        response
    }
}

#[test]
fn monitor_keeps_raw_size_and_gives_small_panels_whole_led_cells() {
    let m = Monitor::default();
    assert_eq!(m.size(1280., (64, 16), false), vec2(144., 36.));
    assert_eq!(m.size(1280., (64, 16), true), vec2(192., 48.));
    assert_eq!(m.size(875., (32, 32), true), vec2(64., 64.));
}

#[test]
fn monitor_can_switch_optics_without_changing_the_output_frame() {
    let ctx = egui::Context::default();
    let mut m = Monitor::default();
    let snapshot = Snapshot {
        playing: true,
        size: (64, 16),
        frame: Arc::new(vec![[225, 30, 22]; 1024]),
        ..Default::default()
    };
    let style = Spacing {
        enabled: false,
        ..Spacing::bk_light()
    };
    let draw = |m: &mut Monitor, style: Option<Spacing>| {
        ctx.run_ui(Default::default(), |ui| {
            let size = m.size(1280., snapshot.size, style.is_some());
            m.show(ui, &snapshot, size, style);
        })
    };
    let led = draw(&mut m, Some(style));
    assert!(m.texture.is_none());
    assert!(
        led.textures_delta
            .set
            .iter()
            .any(|(_, t)| t.image.size() == [48, 48])
    );
    let raw = draw(&mut m, None);
    assert!(
        raw.textures_delta
            .set
            .iter()
            .any(|(_, t)| t.image.size() == [64, 16])
    );
    assert!(Arc::ptr_eq(&snapshot.frame, &m.pixels));
}
