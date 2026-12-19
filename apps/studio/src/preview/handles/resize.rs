use super::{LayerBox, rotate};
use eframe::egui::{Vec2, vec2};
use pixel_core::{Layer, validate_size};

impl LayerBox {
    pub(super) fn resize(self, layer: &mut Layer, edges: [i8; 2], local: Vec2, stretch: bool) {
        let [l, t, r, b] = self.crop;
        let margins = vec2(l.saturating_add(r) as f32, t.saturating_add(b) as f32);
        let visible = self.half() * 2. - margins;
        if visible.min_elem() < 1. {
            return;
        }
        let sides = vec2(f32::from(edges[0]), f32::from(edges[1]));
        let limit = Vec2::splat(4096.) - margins;
        let requested = if stretch {
            (visible + local.round() * sides).clamp(Vec2::splat(1.), limit)
        } else {
            let span = visible * sides;
            let scale = 1. + local.dot(span) / span.length_sq();
            visible * scale.clamp(1. / visible.min_elem(), (limit / visible).min_elem())
        };
        let size = bounded_size(self.half() * 2., requested + margins);
        let resized = Self {
            dims: [size.0, size.1],
            ..self
        };
        let half_delta = resized.half() - self.half();
        let offset = rotate(half_delta * sides, self.angle) - half_delta + self.pixel_offset()
            - resized.pixel_offset();
        layer.origin =
            std::array::from_fn(|i| self.origin[i].saturating_add(offset[i].round() as i32));
        layer.size = (!self.adaptive || resized.dims != self.dims).then_some(size);
    }
}

fn bounded_size(start: Vec2, requested: Vec2) -> (u32, u32) {
    let size_at = |fraction| {
        let size = start + (requested - start) * fraction;
        (size.x.round() as u32, size.y.round() as u32)
    };
    let size = size_at(1.);
    if validate_size(size).is_ok() {
        return size;
    }
    // The total pixel budget can bind before either dimension reaches its limit.
    let (mut low, mut high) = (0., 1.);
    for _ in 0..14 {
        let mid = (low + high) * 0.5;
        if validate_size(size_at(mid)).is_ok() {
            low = mid;
        } else {
            high = mid;
        }
    }
    size_at(low)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::handles::{Drag, Handle};
    use eframe::egui::{Pos2, Rect, pos2};

    fn resize_drag(layer: &Layer, edges: [i8; 2]) -> Drag {
        Drag {
            press: Pos2::ZERO,
            start: LayerBox::new(layer, (64, 16)),
            handle: Handle::Resize(edges),
            scale: 10.,
            index: 0,
        }
    }

    #[test]
    fn all_handles_scale_the_visible_box_about_the_opposite_handle() {
        for angle in [0., 90., -90., 180., 31.] {
            for (edges, opposite) in [
                ([-1, -1], [2, 2]),
                ([1, -1], [3, 3]),
                ([1, 1], [0, 0]),
                ([-1, 1], [1, 1]),
                ([1, 0], [0, 3]),
                ([-1, 0], [1, 2]),
                ([0, 1], [0, 1]),
                ([0, -1], [2, 3]),
            ] {
                let mut layer = Layer {
                    origin: [14, -3],
                    size: Some((11, 8)),
                    angle,
                    crop: [1, 3, 2, 1],
                    flip: [true, false],
                    ..Default::default()
                };
                let anchor = |shape: LayerBox| {
                    let corners =
                        shape.corners(Rect::from_min_size(Pos2::ZERO, vec2(64., 16.)), 1.);
                    corners[opposite[0]].lerp(corners[opposite[1]], 0.5)
                };
                let drag = resize_drag(&layer, edges);
                let delta = vec2(f32::from(edges[0]) * 20., f32::from(edges[1]) * 10.);
                drag.apply(&mut layer, rotate(delta, angle).to_pos2(), false);
                assert_eq!(layer.size, Some((13, 9)));
                assert_eq!(layer.crop, [1, 3, 2, 1]);
                let drift = anchor(LayerBox::new(&layer, (64, 16))) - anchor(drag.start);
                let exact = angle % 90. == 0. && opposite[0] == opposite[1];
                assert!(
                    drift.abs().max_elem() <= if exact { 0. } else { 0.5001 },
                    "{angle}° {edges:?}"
                );
            }
        }
    }

    #[test]
    fn corner_drag_tracks_the_nearest_proportional_size_and_shift_can_toggle_mid_drag() {
        let mut layer = Layer {
            size: Some((8, 4)),
            ..Default::default()
        };
        let drag = resize_drag(&layer, [1, 1]);
        let pos = pos2(30., -10.);
        for (shift, expected) in [(false, (10, 5)), (true, (11, 3)), (false, (10, 5))] {
            drag.apply(&mut layer, pos, shift);
            assert_eq!(layer.size, Some(expected));
            assert_eq!(layer.origin, [0, 0]);
        }
    }

    #[test]
    fn returning_to_the_same_pixel_keeps_the_original_size_mode() {
        for size in [None, Some((64, 16))] {
            let original = Layer {
                size,
                ..Default::default()
            };
            let mut layer = original.clone();
            let drag = resize_drag(&layer, [-1, -1]);
            drag.apply(&mut layer, pos2(80., 20.), false);
            assert_eq!(layer.size, Some((56, 14)));
            drag.apply(&mut layer, pos2(3., 1.), false);
            assert_eq!(layer, original);
        }
    }

    #[test]
    fn proportional_resize_respects_the_final_pixel_and_canvas_limits() {
        let mut layer = Layer {
            size: Some((12, 4)),
            crop: [3, 1, 1, 1],
            ..Default::default()
        };
        let drag = resize_drag(&layer, [1, 0]);
        drag.apply(&mut layer, pos2(-500., 0.), false);
        assert_eq!(layer.size, Some((8, 3)));
        let mut square = Layer {
            size: Some((10, 10)),
            ..Default::default()
        };
        resize_drag(&square, [1, 1]).apply(&mut square, pos2(50000., 50000.), false);
        assert_eq!(square.size, Some((1024, 1024)));
        let mut strip = Layer {
            size: Some((64, 1)),
            ..Default::default()
        };
        resize_drag(&strip, [1, 0]).apply(&mut strip, pos2(50000., 0.), false);
        assert_eq!(strip.size, Some((4096, 64)));
    }
}
