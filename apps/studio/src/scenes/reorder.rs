use crate::editor::reorder::{drag_source, drop_index};
use eframe::egui::{DragAndDrop, Rect, Response, RichText, Sense, Ui};

struct Drag {
    from: usize,
    scene: String,
}

pub(super) fn row(
    ui: &mut Ui,
    id: &str,
    index: usize,
    selected: bool,
    label: RichText,
    playing: bool,
    delivery: String,
) -> Response {
    let response = super::scene_row(
        ui,
        id,
        selected,
        label,
        playing,
        delivery,
        Sense::click_and_drag(),
    );
    drag_source(&response, || Drag {
        from: index,
        scene: id.into(),
    });
    response
}

pub(super) fn finish(ui: &Ui, ids: &[&str], rows: &[Rect]) -> Option<Vec<String>> {
    let drag = DragAndDrop::payload::<Drag>(ui.ctx())?;
    if ids.len() != rows.len() || ids.get(drag.from).copied() != Some(&drag.scene) {
        return None;
    }
    let to = drop_index(ui, rows, drag.from)?;
    let mut order: Vec<_> = ids.iter().map(|id| (*id).into()).collect();
    let moved = order.remove(drag.from);
    order.insert(to, moved);
    Some(order)
}

pub(super) fn replace_visible(all: &[&str], visible: &[&str], order: Vec<String>) -> Vec<String> {
    let mut changes = visible.iter().zip(order).peekable();
    all.iter()
        .map(|&id| {
            changes
                .next_if(|(old, _)| **old == id)
                .map_or_else(|| id.to_owned(), |(_, new)| new)
        })
        .collect()
}

#[test]
fn drag_with_a_filter_preserves_hidden_scene_positions() {
    let all = ["hidden", "a", "between", "b", "c", "last"];
    let moved = ["c", "a", "b"].map(String::from).to_vec();
    assert_eq!(
        replace_visible(&all, &["a", "b", "c"], moved),
        ["hidden", "c", "between", "a", "b", "last"]
    );
}

#[test]
fn library_order_keeps_playback_and_stored_slot_labels_current() {
    let mut doc = pixel_show::Project::default();
    let scene = pixel_core::Scene {
        name: "Scene".into(),
        layers: vec![],
    };
    let first = doc.add_scene(scene.clone(), 1200);
    let second = doc.add_scene(scene, 3400);
    let running = crate::preview::Timeline::new(&doc);
    doc.scene_order = vec![second.clone(), first.clone()];
    assert!(!running.changed(&doc));
    assert_eq!(running.playing_id(0), Some(first.as_str()));
    assert_eq!(running.stored_slot(&doc, &second, &[4, 8], None), Some(8));
}

#[test]
fn dragging_a_scene_commits_once_without_a_manual_scene_click() {
    use eframe::egui::{Context, Event, PointerButton, RawInput, pos2};
    for (from, to, result) in [
        (0, 2, Some(["b", "c", "a"])),
        (2, 0, Some(["c", "a", "b"])),
        (1, 1, None),
        (1, 3, None),
    ] {
        let ctx = Context::default();
        let ids = ["a", "b", "c"];
        let step = |events: Vec<Event>| {
            let mut rows = vec![];
            let mut clicked = None;
            let mut order = None;
            let _ = ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.spacing_mut().item_spacing.y = 3.;
                    rows.clear();
                    for (i, &id) in ids.iter().enumerate() {
                        let r = row(ui, id, i, i == 0, RichText::new(id), i == 1, "1".into());
                        rows.push(r.rect);
                        if r.clicked() {
                            clicked = Some(i);
                        }
                    }
                    order = finish(ui, &ids, &rows);
                },
            );
            (rows, clicked, order)
        };
        let (rows, _, _) = step(vec![]);
        let start = rows[from].center();
        let end = match to {
            0 => pos2(start.x, rows[0].top() + 2.),
            3 => pos2(start.x, rows[2].bottom() + 30.),
            _ => pos2(start.x, rows[to].bottom() - 2.),
        };
        let press = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        step(vec![Event::PointerMoved(start), press(start, true)]);
        let (_, clicked, pending) = step(vec![Event::PointerMoved(end)]);
        assert!(clicked.is_none() && pending.is_none());
        let (_, clicked, order) = step(vec![press(end, false)]);
        assert_eq!(clicked, None);
        assert_eq!(order, result.map(|ids| ids.map(String::from).to_vec()));
        assert_eq!(step(vec![]).2, None);
        step(vec![Event::PointerMoved(start), press(start, true)]);
        let (_, clicked, order) = step(vec![press(start, false)]);
        assert_eq!(clicked, Some(from));
        assert_eq!(order, None);
    }
}
