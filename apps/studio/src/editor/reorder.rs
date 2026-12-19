use eframe::egui::{self, DragAndDrop, PointerButton, Rect, Response, Ui};
use pixel_core::Layer;

struct Drag {
    scene: String,
    from: usize,
    layer: Layer,
}

pub(super) fn button(selected: bool, name: &str) -> egui::Button<'_> {
    egui::Button::selectable(selected, "")
        .left_text(name)
        .truncate()
        .sense(egui::Sense::click_and_drag())
}

pub(super) fn start(row: &Response, scene: &str, from: usize, layer: &Layer) {
    drag_source(row, || Drag {
        scene: scene.into(),
        from,
        layer: layer.clone(),
    });
}

pub(crate) fn drag_source<T: Send + Sync + 'static>(row: &Response, payload: impl FnOnce() -> T) {
    if row.drag_started_by(PointerButton::Primary) {
        DragAndDrop::set_payload(&row.ctx, payload());
    }
    if row.hovered() {
        row.ctx.set_cursor_icon(egui::CursorIcon::Grab);
    }
}

pub(super) fn finish(ui: &Ui, scene: &str, rows: &[Rect], layers: &mut [Layer]) -> Option<usize> {
    let drag = DragAndDrop::payload::<Drag>(ui.ctx())?;
    if drag.scene != scene
        || layers.get(drag.from) != Some(&drag.layer)
        || rows.len() != layers.len()
    {
        return None;
    }
    // Rows run top to bottom, but the first composited layer is at the bottom.
    let last = rows.len() - 1;
    let to = last - drop_index(ui, rows, last - drag.from)?;
    if to > drag.from {
        layers[drag.from..=to].rotate_left(1);
    } else {
        layers[to..=drag.from].rotate_right(1);
    }
    Some(to)
}

pub(crate) fn drop_index(ui: &Ui, rows: &[Rect], from: usize) -> Option<usize> {
    let pos = ui.input(|i| i.pointer.interact_pos())?;
    let list = rows
        .first()?
        .union(*rows.last()?)
        .expand2(egui::vec2(0., 4.));
    let visible = list.intersect(ui.clip_rect());
    if !visible.contains(pos) || ui.ctx().layer_id_at(pos) != Some(ui.layer_id()) {
        return None;
    }
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    let above = rows.partition_point(|r| r.center().y < pos.y);
    let to = above - usize::from(above > from);
    let released = ui.input(|i| i.pointer.button_released(PointerButton::Primary));
    if !released {
        let delta = if pos.y < visible.top() + 16. && list.top() < visible.top() {
            1.
        } else if pos.y > visible.bottom() - 16. && list.bottom() > visible.bottom() {
            -1.
        } else {
            0.
        };
        if delta != 0. {
            ui.scroll_with_delta(egui::vec2(
                0.,
                delta * 360. * ui.input(|i| i.stable_dt.min(0.05)),
            ));
            ui.ctx().request_repaint();
        }
    }
    if to == from {
        return None;
    }
    let y = rows
        .get(above)
        .map_or_else(|| rows.last().unwrap().bottom() + 1., |r| r.top() - 1.);
    let accent = crate::theme::accent(ui);
    ui.painter().hline(list.x_range(), y, (2., accent));
    ui.painter()
        .circle_filled(egui::pos2(list.left(), y), 3., accent);
    if !released {
        return None;
    }
    DragAndDrop::clear_payload(ui.ctx());
    Some(to)
}

#[test]
fn dragging_from_the_label_reorders_once_at_release() {
    use egui::{Event, RawInput, pos2, vec2};
    for (from, to, result) in [(0, 2, "cab"), (2, 0, "bca"), (1, 1, "abc")] {
        let ctx = egui::Context::default();
        let mut layers = ["a", "b", "c"].map(|kind| Layer::new(kind, serde_json::Value::Null));
        let mut rows = Vec::<Rect>::new();
        let mut changes = vec![];
        let mut step = |events: Vec<Event>| {
            let _ = ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.spacing_mut().item_spacing.y = 2.;
                    rows.clear();
                    for (i, layer) in layers.iter().enumerate().rev() {
                        let r = ui.add_sized(vec2(140., 24.), button(false, &layer.kind));
                        start(&r, "scene", i, layer);
                        rows.push(r.rect);
                    }
                    if let Some(i) = finish(ui, "scene", &rows, &mut layers) {
                        changes.push(i);
                    }
                },
            );
            (rows.clone(), changes.clone())
        };
        let (rects, _) = step(vec![]);
        let a = rects[from].center();
        let b = pos2(
            a.x,
            if to == 0 {
                rects[to].top() + 2.
            } else {
                rects[to].bottom() - 2.
            },
        );
        let press = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        step(vec![Event::PointerMoved(a), press(a, true)]);
        assert!(step(vec![Event::PointerMoved(b)]).1.is_empty());
        let (_, moved) = step(vec![press(b, false)]);
        assert_eq!(moved, if from == to { vec![] } else { vec![2 - to] });
        assert_eq!(
            layers.iter().map(|l| l.kind.as_str()).collect::<String>(),
            result
        );
    }
}
