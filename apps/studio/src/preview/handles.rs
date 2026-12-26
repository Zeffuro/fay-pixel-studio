use eframe::egui::{
    self, Color32, CursorIcon, Painter, PointerButton, Pos2, Rect, Response, Stroke, Ui, Vec2,
    pos2, vec2,
};
use pixel_core::{Layer, Scene};
use pixel_show::playback::Snapshot;
use rotation::Rotation;

#[cfg(test)]
mod composition;
mod resize;
mod rotation;

#[derive(Clone, Copy)]
struct LayerBox {
    origin: [i32; 2],
    offset: [i32; 2],
    rotation: f32,
    dims: [u32; 2],
    adaptive: bool,
    crop: [u32; 4],
    angle: f32,
}

impl LayerBox {
    #[cfg(test)]
    fn new(layer: &Layer, stage: (u32, u32)) -> Self {
        Self::at(layer, stage, 0)
    }

    fn at(layer: &Layer, stage: (u32, u32), ms: u64) -> Self {
        let (w, h) = layer.size.unwrap_or(stage);
        let (offset, rotation) = layer.motion_at(ms);
        Self {
            origin: layer.origin,
            offset,
            rotation,
            dims: [w, h],
            adaptive: layer.size.is_none(),
            crop: layer.crop,
            angle: layer.angle + rotation,
        }
    }

    fn half(self) -> Vec2 {
        vec2(self.dims[0] as f32, self.dims[1] as f32) * 0.5
    }

    fn center(self) -> Pos2 {
        let [x, y] = std::array::from_fn(|i| self.origin[i].saturating_add(self.offset[i]));
        pos2(x as f32, y as f32) + self.half()
    }

    fn pixel_offset(self) -> Vec2 {
        // At quarter turns a pixel center on a texel boundary belongs to its positive side.
        if self.dims[0] % 2 != self.dims[1] % 2 {
            match self.angle.rem_euclid(360.) {
                90. => return vec2(0.5, -0.5),
                270. => return vec2(-0.5, 0.5),
                _ => {}
            }
        }
        Vec2::ZERO
    }

    fn display_center(self) -> Pos2 {
        self.center() + self.pixel_offset()
    }

    fn corners(self, canvas: Rect, scale: f32) -> [Pos2; 4] {
        let [l, t, r, b] = self.crop;
        let x = self.dims[0].saturating_sub(r) as f32;
        let y = self.dims[1].saturating_sub(b) as f32;
        let (l, t) = (l as f32, t as f32);
        [vec2(l, t), vec2(x, t), vec2(x, y), vec2(l, y)].map(|p| {
            canvas.min
                + (self.display_center().to_vec2() + rotate(p - self.half(), self.angle)) * scale
        })
    }

    fn edge(self, point: Pos2, scale: f32, alt: bool) -> Option<[i8; 2]> {
        let local = rotate(point - self.display_center(), -self.angle) + self.half();
        let mut edges = [0; 2];
        let mut nearest = (f32::INFINITY, 0, 0);
        for axis in 0..2 {
            let from = (local[axis] - self.crop[axis] as f32) * scale;
            let to =
                (self.dims[axis].saturating_sub(self.crop[axis + 2]) as f32 - local[axis]) * scale;
            if from.min(to) < -7. {
                return None;
            }
            let (distance, side) = if from.abs() < to.abs() {
                (from.abs(), -1)
            } else {
                (to.abs(), 1)
            };
            if distance < nearest.0 {
                nearest = (distance, axis, side);
            }
            if distance <= 6. && (alt || from.min(to) <= (from + to) * 0.3) {
                edges[axis] = side;
            }
        }
        if edges == [0, 0] && alt {
            edges[nearest.1] = nearest.2;
        }
        (edges != [0, 0]).then_some(edges)
    }

    fn outline(self, painter: &Painter, canvas: Rect, scale: f32, color: Color32, handles: bool) {
        let points = self.corners(canvas, scale);
        for i in 0..4 {
            let a = points[i];
            let b = points[(i + 1) % 4];
            let stroke = if handles && self.crop[(i + 1) % 4] > 0 {
                Color32::from_rgb(255, 185, 69)
            } else {
                color
            };
            painter.line_segment([a, b], Stroke::new(1.3, stroke));
        }
        if handles {
            for i in 0..4 {
                let a = points[i];
                let b = points[(i + 1) % 4];
                let handle = |p| {
                    painter.rect(
                        Rect::from_center_size(p, Vec2::splat(7.)),
                        1.,
                        color,
                        Stroke::new(1., Color32::BLACK),
                        egui::StrokeKind::Inside,
                    )
                };
                handle(a);
                if a.distance(b) > 30. {
                    handle(a.lerp(b, 0.5));
                }
            }
        }
    }
}

fn rotate(v: Vec2, angle: f32) -> Vec2 {
    let (sin, cos) = match angle.rem_euclid(360.) {
        0. => (0., 1.),
        90. => (1., 0.),
        180. => (0., -1.),
        270. => (-1., 0.),
        _ => angle.to_radians().sin_cos(),
    };
    vec2(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
}

#[derive(Clone, Copy)]
enum Handle {
    Move,
    Resize([i8; 2]),
    Crop([i8; 2]),
    Rotate(Rotation),
}

impl Handle {
    fn cursor(self, angle: f32, dragging: bool) -> CursorIcon {
        match self {
            Self::Move => CursorIcon::Move,
            Self::Rotate(_) if dragging => CursorIcon::Grabbing,
            Self::Rotate(_) => CursorIcon::Grab,
            Self::Resize([x, y]) | Self::Crop([x, y]) => {
                let direction = vec2(f32::from(x), f32::from(y)).angle().to_degrees() + angle;
                match (direction.rem_euclid(180.) / 45.).round() as u8 {
                    1 => CursorIcon::ResizeNwSe,
                    2 => CursorIcon::ResizeVertical,
                    3 => CursorIcon::ResizeNeSw,
                    _ => CursorIcon::ResizeHorizontal,
                }
            }
        }
    }
}

pub(super) struct Drag {
    press: Pos2,
    start: LayerBox,
    handle: Handle,
    scale: f32,
    index: usize,
}

impl Drag {
    fn apply(&self, layer: &mut Layer, pos: Pos2, shift: bool) {
        let start = self.start;
        let delta = (pos - self.press) / self.scale;
        match self.handle {
            Handle::Rotate(rotation) => {
                rotation.apply(layer, start.angle, self.press, pos, shift);
            }
            Handle::Move => {
                for axis in 0..2 {
                    layer.origin[axis] =
                        start.origin[axis].saturating_add(delta[axis].round() as i32);
                }
            }
            Handle::Resize(edges) => start.resize(layer, edges, rotate(delta, -start.angle), shift),
            Handle::Crop(edges) => {
                let local = rotate(delta, -start.angle).round();
                for (axis, side) in edges.into_iter().enumerate() {
                    if side == 0 {
                        continue;
                    }
                    let change = (local[axis] * f32::from(side)) as i64;
                    let i = if side < 0 { axis } else { axis + 2 };
                    let max = start.dims[axis]
                        .saturating_sub(start.crop[(i + 2) % 4])
                        .saturating_sub(1);
                    layer.crop[i] =
                        (i64::from(start.crop[i]) - change).clamp(0, i64::from(max)) as u32;
                }
            }
        }
    }
}

impl super::Preview {
    pub fn finish_input(&mut self, primary_down: bool) {
        if !primary_down || !self.drag_active {
            self.drag = None;
            self.drag_active = false;
            self.drag_recorded = false;
        }
    }

    pub(super) fn interact(
        &mut self,
        ui: &Ui,
        response: &Response,
        canvas: Rect,
        scene: &mut Scene,
        selected: &mut usize,
        snapshot: &Snapshot,
    ) {
        let size = snapshot.size;
        let ms = snapshot.elapsed_ms;
        let shape_at = |layer: &Layer| LayerBox::at(layer, size, ms);
        let bounds = self.bounds;
        let scale = canvas.width() / size.0 as f32;
        let modifiers = ui.input(|i| i.modifiers);
        let alt = modifiers.alt;
        let painter = ui.painter_at(response.rect);
        let cursor = response
            .interact_pointer_pos()
            .or_else(|| response.hover_pos());
        let delta = response.total_drag_delta().unwrap_or_default();
        let press = cursor.map(|p| p - delta);
        let visible = scene.layers.get(*selected).filter(|l| l.visible);
        let active = visible.filter(|l| !l.locked);
        let inside = press.is_some_and(|pos| {
            let p = (pos - canvas.min) / scale;
            visible.is_some_and(|l| l.contains_at(size, p.x, p.y, ms))
        });
        let handle = press.and_then(|pos| {
            let layer = shape_at(active.filter(|_| bounds || alt)?);
            if !alt
                && let Some(rotation) = Rotation::new(layer, canvas, scale, painter.clip_rect())
                && rotation.knob.distance(pos) <= 9.
            {
                return Some(Handle::Rotate(rotation));
            }
            layer
                .edge(((pos - canvas.min) / scale).to_pos2(), scale, alt)
                .map(if alt { Handle::Crop } else { Handle::Resize })
        });
        if response.hovered()
            && !response.dragged()
            && let (Some(handle), Some(layer)) = (handle.or(inside.then_some(Handle::Move)), active)
        {
            ui.ctx()
                .set_cursor_icon(handle.cursor(shape_at(layer).angle, false));
        }
        if response.secondary_clicked()
            && !inside
            && let Some(pos) = cursor
        {
            let p = (pos - canvas.min) / scale;
            if let Some(index) = scene
                .layers
                .iter()
                .rposition(|l| l.visible && l.contains_at(size, p.x, p.y, ms))
            {
                *selected = index;
            }
        }
        let dragging = response.drag_started_by(PointerButton::Primary);
        if response.clicked() || dragging {
            self.drag = None;
            self.drag_recorded = false;
            if let Some(press) = press {
                let p = ((press - canvas.min) / scale).to_pos2();
                let pick = if handle.is_some() || (dragging && inside && active.is_some()) {
                    Some(*selected)
                } else {
                    scene
                        .layers
                        .iter()
                        .rposition(|l| l.visible && !l.locked && l.contains_at(size, p.x, p.y, ms))
                };
                if let Some(index) = pick {
                    *selected = index;
                    let start = shape_at(&scene.layers[index]);
                    let handle = handle
                        .or_else(|| {
                            if alt {
                                start.edge(p, scale, true).map(Handle::Crop)
                            } else {
                                None
                            }
                        })
                        .unwrap_or(Handle::Move);
                    if dragging {
                        self.drag = Some(Drag {
                            press,
                            start,
                            handle,
                            scale,
                            index,
                        });
                    }
                }
            }
        }
        if !response.dragged_by(PointerButton::Primary)
            && !response.drag_stopped_by(PointerButton::Primary)
        {
            self.drag = None;
            self.drag_recorded = false;
        }
        self.drag_active = self.drag.is_some();
        if let Some(layer) = scene
            .layers
            .get_mut(*selected)
            .filter(|l| !l.locked && l.visible)
        {
            if let Some(drag) = &self.drag
                && drag.index == *selected
            {
                ui.ctx()
                    .set_cursor_icon(drag.handle.cursor(drag.start.angle, true));
                if let Some(pos) = cursor.or_else(|| ui.input(|i| i.pointer.latest_pos())) {
                    drag.apply(layer, pos, modifiers.shift);
                }
            } else if ui.memory(|m| m.focused().is_none() && m.top_modal_layer().is_none()) {
                use egui::Key::*;
                for (key, axis, step) in [
                    (ArrowLeft, 0, -1),
                    (ArrowRight, 0, 1),
                    (ArrowUp, 1, -1),
                    (ArrowDown, 1, 1),
                ] {
                    if ui.input(|i| !i.modifiers.command && i.key_pressed(key)) {
                        layer.origin[axis] = layer.origin[axis].saturating_add(step);
                    }
                }
            }
        }
        if bounds {
            for (i, l) in scene.layers.iter().enumerate().filter(|(_, l)| l.visible) {
                if i != *selected {
                    shape_at(l).outline(
                        &painter,
                        canvas,
                        scale,
                        Color32::from_white_alpha(82),
                        false,
                    );
                }
            }
        }
        let drag = self.drag.as_ref().filter(|d| d.index == *selected);
        if (bounds || alt || drag.is_some_and(|d| matches!(d.handle, Handle::Crop(_))))
            && let Some(layer) = scene.layers.get(*selected).filter(|l| l.visible)
        {
            let color = if layer.locked {
                Color32::GRAY
            } else {
                crate::theme::accent(ui)
            };
            let shape = shape_at(layer);
            shape.outline(&painter, canvas, scale, color, !layer.locked);
            if !layer.locked && bounds {
                if let Some(Drag {
                    handle: Handle::Rotate(rotation),
                    ..
                }) = drag
                {
                    rotation.on_layer(shape, canvas, scale).draw(
                        &painter,
                        color,
                        Some(shape.angle),
                    );
                } else if !alt
                    && let Some(rotation) = Rotation::new(shape, canvas, scale, painter.clip_rect())
                {
                    rotation.draw(&painter, color, None);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gesture(
        scene: &mut Scene,
        start: Pos2,
        dx: f32,
        pointer: PointerButton,
        alt: bool,
        shift: bool,
    ) -> usize {
        use egui::{Event, Modifiers, RawInput, Sense};
        let ctx = egui::Context::default();
        let mut view = super::super::Preview::new(Default::default());
        let modifiers = Modifiers {
            alt,
            shift,
            ..Default::default()
        };

        let end = start + vec2(dx, 0.);
        let button = |pressed, pos| Event::PointerButton {
            pos,
            button: pointer,
            pressed,
            modifiers,
        };
        let mut selected = 0;
        for events in [
            vec![],
            vec![Event::PointerMoved(start), button(true, start)],
            vec![Event::PointerMoved(start.lerp(end, 0.5))],
            vec![Event::PointerMoved(end), button(false, end)],
        ] {
            let _ = ctx.run_ui(
                RawInput {
                    modifiers,
                    events,
                    ..Default::default()
                },
                |ui| {
                    let (_, r) = ui.allocate_exact_size(vec2(700., 210.), Sense::click_and_drag());
                    view.interact(
                        ui,
                        &r,
                        Rect::from_min_size(pos2(20., 20.), vec2(640., 160.)),
                        scene,
                        &mut selected,
                        &Snapshot {
                            size: (64, 16),
                            elapsed_ms: 250,
                            ..Default::default()
                        },
                    );
                    view.finish_input(ui.input(|i| i.pointer.primary_down()));
                },
            );
        }
        assert!(!view.drag_active);
        selected
    }

    #[test]
    fn drag_and_context_menu_keep_covered_selection_but_click_picks_top() {
        let mut scene = Scene {
            name: String::new(),
            layers: vec![
                Layer {
                    size: Some((10, 10)),
                    ..Default::default()
                },
                Layer::default(),
            ],
        };
        let inside = pos2(110., 90.);
        assert_eq!(
            gesture(
                &mut scene,
                inside,
                0.,
                PointerButton::Secondary,
                false,
                false
            ),
            0
        );
        assert_eq!(
            gesture(
                &mut scene,
                pos2(250., 90.),
                0.,
                PointerButton::Secondary,
                false,
                false
            ),
            1
        );
        assert_eq!(
            gesture(&mut scene, inside, 0., PointerButton::Primary, false, false),
            1
        );
        assert_eq!(
            gesture(
                &mut scene,
                inside,
                30.,
                PointerButton::Primary,
                false,
                false
            ),
            0
        );
        assert_eq!(scene.layers[0].origin, [3, 0]);
        assert_eq!(scene.layers[1].origin, [0, 0]);
        assert_eq!(
            gesture(
                &mut scene,
                pos2(250., 90.),
                30.,
                PointerButton::Primary,
                false,
                false
            ),
            1
        );
        assert_eq!(scene.layers[1].origin, [3, 0]);
        scene.layers[0].locked = true;
        assert_eq!(
            gesture(
                &mut scene,
                inside,
                30.,
                PointerButton::Primary,
                false,
                false
            ),
            1
        );
        scene.layers[0].locked = false;
        scene.layers[0].visible = false;
        assert_eq!(
            gesture(
                &mut scene,
                inside,
                30.,
                PointerButton::Primary,
                false,
                false
            ),
            1
        );
        assert_eq!(scene.layers[0].origin, [3, 0]);
        assert_eq!(scene.layers[1].origin, [9, 0]);
    }

    #[test]
    fn drag_follows_the_animated_hit_box_and_moves_only_the_base() {
        let mut layer = Layer {
            origin: [2, 3],
            size: Some((10, 4)),
            tempo: 200,
            ..Default::default()
        };
        layer.animation.keys.push(pixel_core::Keyframe {
            ms: 1000,
            offset: [40, 6],
            rotation: 180.,
            ..Default::default()
        });
        let mut scene = Scene {
            name: String::new(),
            layers: vec![layer.clone(), Layer::default()],
        };
        assert_eq!(
            gesture(
                &mut scene,
                pos2(290., 130.),
                30.,
                PointerButton::Primary,
                false,
                false
            ),
            0
        );
        layer.origin[0] += 3;
        assert_eq!(scene.layers[0], layer);
        assert_eq!(
            gesture(
                &mut scene,
                pos2(120., 70.),
                0.,
                PointerButton::Secondary,
                false,
                false
            ),
            1
        );
    }

    #[test]
    fn covered_layer_keeps_crop_handles_and_only_moves_inside_rotated_crop() {
        let mut scene = Scene {
            name: String::new(),
            layers: vec![
                Layer {
                    size: Some((20, 10)),
                    origin: [0, 3],
                    angle: 90.,
                    ..Default::default()
                },
                Layer::default(),
            ],
        };
        let drag = |scene: &mut Scene, x, alt| {
            gesture(
                scene,
                pos2(x, 100.),
                30.,
                PointerButton::Primary,
                alt,
                false,
            )
        };
        assert_eq!(drag(&mut scene, 70., true), 0);
        assert_eq!(scene.layers[0].crop, [0, 0, 0, 3]);
        assert_eq!(drag(&mut scene, 80., false), 1);
        assert_eq!(drag(&mut scene, 120., false), 0);
        assert_eq!(scene.layers[0].origin, [3, 3]);
        assert_eq!(scene.layers[1].origin, [3, 0]);
    }

    #[test]
    fn pointer_drag_moves_resizes_or_crops_and_respects_locks() {
        for (x, alt, shift, locked, expected) in [
            (100., false, false, false, ([3, 0], None, [0; 4])),
            (20., false, false, false, ([3, 1], Some((61, 15)), [0; 4])),
            (20., false, true, false, ([3, 0], Some((61, 16)), [0; 4])),
            (20., true, false, false, ([0, 0], None, [3, 0, 0, 0])),
            (20., true, true, false, ([0, 0], None, [3, 0, 0, 0])),
            (20., true, false, true, ([0, 0], None, [0; 4])),
        ] {
            let mut scene = Scene {
                name: String::new(),
                layers: vec![Layer {
                    locked,
                    ..Default::default()
                }],
            };
            gesture(
                &mut scene,
                pos2(x, 90.),
                30.,
                PointerButton::Primary,
                alt,
                shift,
            );
            let layer = &scene.layers[0];
            assert_eq!((layer.origin, layer.size, layer.crop), expected);
        }
    }
    fn crop_or_stretch(layer: &mut Layer, edges: [i8; 2], crop: bool, delta: Vec2) {
        Drag {
            press: Pos2::ZERO,
            start: LayerBox::new(layer, (64, 16)),
            handle: if crop {
                Handle::Crop(edges)
            } else {
                Handle::Resize(edges)
            },
            scale: 1.,
            index: 0,
        }
        .apply(layer, delta.to_pos2(), !crop);
    }
    #[test]
    fn crop_in_local_space_never_erases_the_final_pixel() {
        let mut layer = Layer {
            angle: 90.,
            flip: [true, true],
            crop: [0, 0, 3, 2],
            ..Default::default()
        };
        crop_or_stretch(&mut layer, [-1, -1], true, vec2(-4., 2.));
        assert_eq!(layer.crop, [2, 4, 3, 2]);
        crop_or_stretch(&mut layer, [-1, -1], true, vec2(-80., 70.));
        assert_eq!(layer.crop, [60, 13, 3, 2]);
        crop_or_stretch(&mut layer, [-1, -1], true, vec2(80., -70.));
        assert_eq!(layer.crop, [0, 0, 3, 2]);
        assert_eq!(layer.origin, [0; 2]);
        assert_eq!(layer.size, None);
    }

    #[test]
    fn rotated_resize_keeps_opposite_edge_and_respects_crop() {
        let mut layer = Layer {
            angle: 90.,
            crop: [2, 0, 2, 0],
            ..Default::default()
        };
        crop_or_stretch(&mut layer, [1, 0], false, vec2(0., -10.));
        assert_eq!(layer.size, Some((54, 16)));
        assert_eq!(layer.origin, [5, -5]);
        crop_or_stretch(&mut layer, [-1, 0], false, vec2(0., 100.));
        assert_eq!(layer.size, Some((5, 16)));
    }

    #[test]
    fn quarter_turn_resize_adds_only_the_dragged_column() {
        let visible = |layer: &Layer| {
            let mut bounds = Rect::NOTHING;
            for y in 0..30 {
                for x in 0..30 {
                    if layer.contains((30, 30), x as f32 + 0.5, y as f32 + 0.5) {
                        bounds.extend_with(pos2(x as f32, y as f32));
                    }
                }
            }
            bounds
        };
        for angle in [90., -90.] {
            for side in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
                let mut layer = Layer {
                    origin: [10, 10],
                    size: Some((10, 6)),
                    angle,
                    crop: [1, 1, 2, 1],
                    ..Default::default()
                };
                let delta = rotate(vec2(f32::from(side[0]), f32::from(side[1])), angle);
                for _ in 0..2 {
                    let mut expected = visible(&layer);
                    expected.min += delta.min(Vec2::ZERO);
                    expected.max += delta.max(Vec2::ZERO);
                    crop_or_stretch(&mut layer, side, false, delta);
                    assert_eq!(visible(&layer), expected, "{angle}° {side:?}");
                    let shape = LayerBox::new(&layer, (30, 30));
                    let corners =
                        shape.corners(Rect::from_min_size(Pos2::ZERO, Vec2::splat(30.)), 1.);
                    let outline = Rect::from_points(&corners);
                    assert_eq!(outline.min, expected.min);
                    assert_eq!(outline.max, expected.max + Vec2::splat(1.));
                    assert_eq!(shape.edge(corners[0], 24., false), Some([-1, -1]));
                }
            }
        }
    }

    #[test]
    fn tiny_rotated_handles_keep_their_centers_clickable_and_the_middle_movable() {
        let layer = Layer {
            size: Some((2, 2)),
            angle: 45.,
            ..Default::default()
        };
        let shape = LayerBox::new(&layer, (64, 16));
        let corner = shape.center() + rotate(vec2(1., -1.), 45.);
        assert_eq!(shape.edge(corner, 5., false), Some([1, -1]));
        assert_eq!(shape.edge(shape.center(), 5., false), None);
        assert_eq!(
            Handle::Resize([1, -1]).cursor(45., false),
            CursorIcon::ResizeHorizontal
        );
        assert_eq!(
            Handle::Crop([1, 0]).cursor(-90., true),
            CursorIcon::ResizeVertical
        );
    }

    #[test]
    fn crop_handles_track_the_visible_rotated_rectangle() {
        let layer = Layer {
            angle: 90.,
            crop: [4, 0, 2, 3],
            ..Default::default()
        };
        let rect = LayerBox::new(&layer, (64, 16));
        assert_eq!(rect.edge(pos2(40., -20.), 10., true), Some([-1, -1]));
        assert_eq!(rect.edge(pos2(32., -19.), 10., false), None);
        assert_eq!(rect.edge(pos2(32., -19.), 10., true), Some([-1, 0]));
        assert_eq!(rect.edge(pos2(1., 1.), 10., true), None);
    }
}
