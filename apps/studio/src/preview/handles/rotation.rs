use super::{LayerBox, rotate};
use eframe::egui::{Color32, FontId, Painter, Pos2, Rect, Stroke, Vec2, vec2};
use pixel_core::Layer;

#[derive(Clone, Copy)]
pub(super) struct Rotation {
    pivot: Pos2,
    stem: Pos2,
    pub(super) knob: Pos2,
    side: usize,
    offset: f32,
    key_rotation: f32,
}

impl Rotation {
    fn at(layer: LayerBox, corners: &[Pos2; 4], pivot: Pos2, side: usize, offset: f32) -> Self {
        let stem = corners[side].lerp(corners[(side + 1) % 4], 0.5);
        let normal = rotate(Vec2::UP, layer.angle + side as f32 * 90.);
        let knob = stem + normal * offset;
        Self {
            pivot,
            stem,
            knob,
            side,
            offset,
            key_rotation: layer.rotation,
        }
    }

    pub(super) fn new(layer: LayerBox, canvas: Rect, scale: f32, clip: Rect) -> Option<Self> {
        let pivot = canvas.min + layer.center().to_vec2() * scale;
        let corners = layer.corners(canvas, scale);
        // A fitted square can leave too little room for an outside handle on any side.
        for offset in [24., -24.] {
            for side in [0, 2, 1, 3] {
                let handle = Self::at(layer, &corners, pivot, side, offset);
                if clip.shrink(8.).contains(handle.knob)
                    && handle.knob.distance(pivot) >= 16.
                    && (offset > 0. || corners[side].distance(corners[(side + 3) % 4]) >= 40.)
                {
                    return Some(handle);
                }
            }
        }
        None
    }

    pub(super) fn apply(self, layer: &mut Layer, start: f32, press: Pos2, pos: Pos2, snap: bool) {
        let from = press - self.pivot;
        let to = pos - self.pivot;
        if to.length() < 4. {
            return;
        }
        let delta = (from.x * to.y - from.y * to.x)
            .atan2(from.dot(to))
            .to_degrees();
        let mut angle = start + delta;
        if snap {
            angle = (angle / 15.).round() * 15.;
        }
        angle -= self.key_rotation;
        let turns = ((layer.angle - angle) / 360.).round();
        layer.angle = (angle + turns * 360.) % 360.;
    }

    pub(super) fn on_layer(self, layer: LayerBox, canvas: Rect, scale: f32) -> Self {
        let pivot = canvas.min + layer.center().to_vec2() * scale;
        Self::at(
            layer,
            &layer.corners(canvas, scale),
            pivot,
            self.side,
            self.offset,
        )
    }

    pub(super) fn draw(self, painter: &Painter, color: Color32, angle: Option<f32>) {
        painter.line_segment([self.stem, self.knob], Stroke::new(1.5, color));
        painter.circle(self.knob, 6., color, Stroke::new(1., Color32::BLACK));
        painter.circle_filled(self.knob, 2.5, Color32::BLACK);
        if let Some(angle) = angle {
            painter.circle(self.pivot, 3.5, Color32::BLACK, Stroke::new(1.5, color));
            let label = painter.layout_no_wrap(
                format!("{angle:.1}°"),
                FontId::monospace(12.),
                Color32::WHITE,
            );
            let bounds = painter.clip_rect().shrink(4.).shrink2(label.size() * 0.5);
            if !bounds.is_positive() {
                return;
            }
            let center = bounds.clamp(self.knob + vec2(12., 12.) + label.size() * 0.5);
            let rect = Rect::from_center_size(center, label.size());
            painter.rect_filled(rect.expand(3.), 3., Color32::from_black_alpha(220));
            painter.galley(rect.min, label, Color32::WHITE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::Preview;
    use eframe::egui::{self, Event, Modifiers, PointerButton, RawInput, Sense, pos2};
    use pixel_core::Scene;

    #[test]
    fn rotation_tracks_the_uncropped_pivot_and_shift_through_release() {
        let canvas = Rect::from_min_size(pos2(60., 50.), vec2(640., 160.));
        let layer = Layer {
            origin: [6, 2],
            size: Some((20, 12)),
            angle: 10.,
            crop: [5, 2, 1, 1],
            flip: [true, false],
            ..Default::default()
        };
        let pivot = pos2(220., 130.);
        let press = pivot + rotate(vec2(20., -64.), 10.) + vec2(3., -2.);
        let at = |angle| pivot + rotate(press - pivot, angle);
        for (bounds, locked, button) in [
            (true, false, PointerButton::Primary),
            (true, true, PointerButton::Primary),
            (false, false, PointerButton::Primary),
            (true, false, PointerButton::Middle),
        ] {
            let rotates = bounds && !locked && button == PointerButton::Primary;
            let ctx = egui::Context::default();
            let mut view = Preview::new(Default::default());
            view.bounds = bounds;
            let original = Layer {
                locked,
                ..layer.clone()
            };
            let mut scene = Scene {
                name: String::new(),
                layers: vec![original.clone()],
            };
            let mut selected = 0;
            let mut records = 0;
            for (pos, down, shift, expected) in [
                (press, None, false, 10.),
                (press, Some(true), false, 10.),
                (at(24.), None, false, 34.),
                (at(24.), None, true, 30.),
                (at(24.), None, false, 34.),
                (pivot, None, false, 34.),
                (at(64.), Some(false), true, 75.),
            ] {
                let modifiers = Modifiers {
                    shift,
                    ..Default::default()
                };
                let mut events = vec![Event::PointerMoved(pos)];
                if let Some(pressed) = down {
                    events.push(Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers,
                    });
                }
                let _ = ctx.run_ui(
                    RawInput {
                        modifiers,
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let (_, response) =
                            ui.allocate_exact_size(vec2(760., 300.), Sense::click_and_drag());
                        view.interact(
                            ui,
                            &response,
                            canvas,
                            &mut scene,
                            &mut selected,
                            &pixel_show::playback::Snapshot {
                                size: (64, 16),
                                ..Default::default()
                            },
                        );
                        if view.drag_active && !view.drag_recorded {
                            view.drag_recorded = true;
                            records += 1;
                        }
                        view.finish_input(ui.input(|i| i.pointer.primary_down()));
                    },
                );
                let layer = &scene.layers[0];
                let expected = if rotates { expected } else { original.angle };
                assert!(
                    (layer.angle - expected).abs() < 0.001,
                    "got {} expected {expected}",
                    layer.angle
                );
                assert_eq!(
                    *layer,
                    Layer {
                        angle: layer.angle,
                        ..original.clone()
                    }
                );
            }
            assert_eq!(records, usize::from(rotates));
            assert!(!view.drag_active && !view.drag_recorded);
        }
    }

    #[test]
    fn fitted_square_keeps_a_reachable_knob_and_rotation_crosses_the_angle_seam() {
        let canvas = Rect::from_min_size(pos2(12., 12.), Vec2::splat(160.));
        let mut layer = Layer::default();
        let shape = LayerBox::new(&layer, (16, 16));
        let rotation = Rotation::new(shape, canvas, 10., canvas.expand(12.)).unwrap();
        assert_eq!(rotation.knob, pos2(92., 36.));
        for angle in [179., 181., 270., 350., 360.] {
            let pos = rotation.pivot + rotate(rotation.knob - rotation.pivot, angle);
            rotation.apply(&mut layer, 0., rotation.knob, pos, false);
            assert!((layer.angle - angle % 360.).abs() < 0.001);
            let handle = rotation.on_layer(LayerBox::new(&layer, (16, 16)), canvas, 10.);
            assert!(handle.knob.distance(pos) < 0.001);
        }
    }
}
