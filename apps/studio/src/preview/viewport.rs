use eframe::egui::{self, PointerButton, Rect, Response, Ui, Vec2, vec2};

pub(super) struct Viewport {
    zoom: f32,
    pan: Vec2,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: Vec2::ZERO,
        }
    }
}

impl Viewport {
    pub fn controls(&mut self, ui: &mut Ui, fit: &str, hint: &str) {
        let mut percent = (self.zoom * 100.).round() as i32;
        if ui
            .add(
                egui::DragValue::new(&mut percent)
                    .range(10..=400)
                    .suffix("%"),
            )
            .on_hover_text(hint)
            .changed()
        {
            self.zoom = percent as f32 / 100.;
        }
        if ui.small_button(fit).on_hover_text(hint).clicked() {
            *self = Self::default();
        }
    }

    fn zoom_at(&mut self, offset: Vec2, factor: f32) {
        let zoom = (self.zoom * factor).clamp(0.1, 4.);
        self.pan = offset - (offset - self.pan) * (zoom / self.zoom);
        self.zoom = zoom;
    }

    pub fn rect(&mut self, response: &Response, size: (u32, u32)) -> Rect {
        let area = response.rect;
        if response.hovered()
            && !response.dragged()
            && let Some(pointer) = response.hover_pos()
        {
            let scroll = response.ctx.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0. {
                self.zoom_at(pointer - area.center(), (scroll * 0.004).exp());
            }
        }
        if response.dragged_by(PointerButton::Middle) {
            self.pan += response.drag_delta();
            response.ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        let scale = fit_scale(area, size) * self.zoom;
        let dims = vec2(size.0 as f32, size.1 as f32) * scale;
        let limit = (dims - area.size()).max(Vec2::ZERO) * 0.5;
        self.pan = self.pan.clamp(-limit, limit);
        Rect::from_center_size(area.center() + self.pan, dims)
    }
}

pub(super) fn fit_scale(area: Rect, size: (u32, u32)) -> f32 {
    let scale = ((area.width() - 24.) / size.0 as f32)
        .min((area.height() - 24.) / size.1 as f32)
        .max(0.01);
    if scale >= 2. { scale.floor() } else { scale }
}

#[test]
fn zoom_preserves_pointer_anchor_and_limits() {
    let mut view = Viewport::default();
    let pointer = vec2(80., 25.);
    view.zoom_at(pointer, 1.5);
    assert_eq!((pointer - view.pan) / view.zoom, pointer);
    view.zoom_at(pointer, 20.);
    assert_eq!(view.zoom, 4.);
    view.zoom_at(pointer, 0.01);
    assert_eq!(view.zoom, 0.1);
}
