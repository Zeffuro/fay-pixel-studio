use super::{Action, Dialog, Editor, Layer, Tab};
use crate::i18n::I18n;
use eframe::egui::{self, Key, Ui};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Command {
    Up,
    Down,
    Top,
    Bottom,
    Inspect,
    Copy,
    Paste,
    Reset,
    Rotate(i16),
    Flip(usize),
    Fit,
    Stretch,
    Center,
    CenterX,
    CenterY,
    Lock,
    Visible,
    Rename,
    Duplicate,
    Remove,
}
use Command::*;

#[derive(Clone, Copy)]
pub(crate) struct Geometry {
    origin: [i32; 2],
    size: Option<(u32, u32)>,
    angle: f32,
    flip: [bool; 2],
    crop: [u32; 4],
}

impl Geometry {
    fn read(l: &Layer) -> Self {
        Self {
            origin: l.origin,
            size: l.size,
            angle: l.angle,
            flip: l.flip,
            crop: l.crop,
        }
    }

    fn apply(self, l: &mut Layer) {
        l.origin = self.origin;
        l.size = self.size;
        l.angle = self.angle;
        l.flip = self.flip;
        l.crop = self.crop;
    }
}

const KEYS: &[(Command, Key, &str)] = &[
    (Up, Key::ArrowUp, "Ctrl+Up"),
    (Down, Key::ArrowDown, "Ctrl+Down"),
    (Top, Key::Home, "Ctrl+Home"),
    (Bottom, Key::End, "Ctrl+End"),
    (Inspect, Key::E, "Ctrl+E"),
    (Copy, Key::C, "Ctrl+Shift+C"),
    (Paste, Key::V, "Ctrl+Shift+V"),
    (Reset, Key::R, "Ctrl+R"),
    (Fit, Key::F, "Ctrl+F"),
    (Center, Key::D, "Ctrl+D"),
    (Rename, Key::F2, "F2"),
    (Remove, Key::Delete, "Del"),
];

pub(super) fn shortcut(input: &egui::InputState) -> Option<Command> {
    let m = input.modifiers;
    KEYS.iter().find_map(|&(op, key, _)| {
        (!m.alt
            && m.command != matches!(op, Rename | Remove)
            && m.shift == matches!(op, Copy | Paste)
            && input.key_pressed(key))
        .then_some(op)
    })
}

impl Command {
    fn allowed(self, locked: bool, index: usize, count: usize, copied: bool) -> bool {
        match self {
            Up | Top => index + 1 < count,
            Down | Bottom => index > 0,
            Lock | Visible | Inspect | Copy | Duplicate => true,
            Paste => !locked && copied,
            _ => !locked,
        }
    }
}

pub(crate) fn menu(
    ui: &mut Ui,
    lang: &I18n,
    layer: &Layer,
    index: usize,
    count: usize,
    copied: bool,
) -> Option<Command> {
    let mut result = None;
    let mut item = |ui: &mut Ui, op: Command, label: &str| {
        let shortcut = KEYS.iter().find(|k| k.0 == op).map_or("", |k| k.2);
        let button = egui::Button::new(lang.t(label))
            .shortcut_text(shortcut)
            .selected(matches!(op, Visible) && layer.visible);
        if ui
            .add_enabled(op.allowed(layer.locked, index, count, copied), button)
            .clicked()
        {
            result = Some(op);
            ui.close();
        }
    };
    item(ui, Visible, "inspector-visible");
    item(
        ui,
        Lock,
        if layer.locked {
            "inspector-unlock"
        } else {
            "inspector-lock"
        },
    );
    ui.separator();
    ui.menu_button(lang.t("layer-order"), |ui| {
        item(ui, Up, "up");
        item(ui, Down, "down");
        item(ui, Top, "layer-top");
        item(ui, Bottom, "layer-bottom");
    });
    ui.menu_button(lang.t("inspector-transform"), |ui| {
        item(ui, Inspect, "layer-edit-transform");
        item(ui, Copy, "layer-copy-transform");
        item(ui, Paste, "layer-paste-transform");
        item(ui, Reset, "inspector-reset");
        ui.separator();
        item(ui, Rotate(90), "layer-cw");
        item(ui, Rotate(-90), "layer-ccw");
        item(ui, Rotate(180), "layer-half");
        item(ui, Flip(0), "inspector-flip-x");
        item(ui, Flip(1), "inspector-flip-y");
        ui.separator();
        item(ui, Fit, "layer-fit");
        item(ui, Stretch, "layer-stretch");
        item(ui, Center, "inspector-center");
        item(ui, CenterX, "layer-center-x");
        item(ui, CenterY, "layer-center-y");
    });
    ui.separator();
    item(ui, Rename, "layer-rename");
    item(ui, Duplicate, "duplicate");
    item(ui, Remove, "remove");
    result
}

impl Editor {
    pub(crate) fn layer_command(&mut self, id: &str, index: usize, op: Command) {
        let stage = self.doc.wall().map(|w| w.size()).unwrap_or((64, 16));
        let Some(scene) = self.doc.scenes.get_mut(id) else {
            return;
        };
        let count = scene.layers.len();
        let Some(layer) = scene.layers.get_mut(index) else {
            return;
        };
        if !op.allowed(layer.locked, index, count, self.copied_transform.is_some()) {
            return;
        }
        self.layer = index;
        self.output = false;
        match op {
            Up => self.apply_layer(id, index, Action::Up),
            Down => self.apply_layer(id, index, Action::Down),
            Top | Bottom => {
                self.layer = if op == Top { count - 1 } else { 0 };
                let layer = scene.layers.remove(index);
                scene.layers.insert(self.layer, layer);
            }
            Duplicate => self.apply_layer(id, index, Action::Copy),
            Remove => self.apply_layer(id, index, Action::Remove),
            Rename => {
                let dialog = Dialog::Rename(id.into(), index, layer.clone());
                self.edit_dialog(dialog);
            }
            Inspect => self.focus = Some(Tab::Inspector),
            Lock => layer.locked = !layer.locked,
            Visible => layer.visible = !layer.visible,
            Copy => self.copied_transform = Some(Geometry::read(layer)),
            Paste => {
                if let Some(value) = self.copied_transform {
                    value.apply(layer)
                }
            }
            Reset => crate::inspector::reset(layer),
            Rotate(deg) => layer.angle = (layer.angle + deg as f32).rem_euclid(360.),
            Flip(axis) => layer.flip[axis] = !layer.flip[axis],
            Fit | Stretch | Center | CenterX | CenterY => align(layer, stage, op),
        }
    }
}

fn align(layer: &mut Layer, stage: (u32, u32), op: Command) {
    if op == Stretch {
        layer.origin = [0; 2];
        layer.size = None;
        layer.angle = 0.;
        layer.crop = [0; 4];
        return;
    }
    let (w, h) = layer.size.unwrap_or(stage);
    let [l, t, r, b] = layer.crop;
    let width = w.saturating_sub(l.saturating_add(r));
    let height = h.saturating_sub(t.saturating_add(b));
    if width == 0 || height == 0 {
        return;
    }
    let (sin, cos) = layer.angle.to_radians().sin_cos();
    if op == Fit {
        let bound_x = width as f32 * cos.abs() + height as f32 * sin.abs();
        let bound_y = width as f32 * sin.abs() + height as f32 * cos.abs();
        let scale = (stage.0 as f32 / bound_x)
            .min(stage.1 as f32 / bound_y)
            .min(4096. / w.max(h) as f32)
            .min((1_048_576. / (w as f32 * h as f32)).sqrt());
        let resize = |v: u32| (v as f32 * scale + 0.0001).floor() as u32;
        let size = (resize(w).max(1), resize(h).max(1));
        layer.size = Some(size);
        layer.crop = layer.crop.map(resize);
        crate::inspector::clamp_crop(&mut layer.crop, size);
    }
    let (w, h) = layer.size.unwrap_or(stage);
    let [l, t, r, b] = layer.crop;
    let x = l as f32 - r as f32;
    let y = t as f32 - b as f32;
    if op != CenterY {
        layer.origin[0] = ((stage.0 as f32 - w as f32 - x * cos + y * sin) * 0.5).floor() as i32;
    }
    if op != CenterX {
        layer.origin[1] = ((stage.1 as f32 - h as f32 - x * sin - y * cos) * 0.5).floor() as i32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fit_preserves_proportions_and_paste_leaves_playback_alone() {
        let mut layer = Layer::new("text", serde_json::json!({}));
        layer.size = Some((20, 10));
        align(&mut layer, (64, 16), Fit);
        assert_eq!(layer.size, Some((32, 16)));
        assert_eq!(layer.origin, [16, 0]);
        let geo = Geometry::read(&layer);
        layer.opacity = 22;
        layer.tempo = 75;
        align(&mut layer, (64, 16), Stretch);
        geo.apply(&mut layer);
        assert_eq!(
            (layer.origin, layer.opacity, layer.tempo),
            ([16, 0], 22, 75)
        );
        layer.crop = [4, 2, 0, 0];
        align(&mut layer, (64, 16), CenterX);
        assert_eq!(layer.origin, [14, 0]);
    }

    #[test]
    fn menu_and_keys_share_lock_clipboard_and_stack_boundaries() {
        assert!(!Paste.allowed(false, 0, 1, false));
        assert!(!Paste.allowed(true, 0, 1, true));
        assert!(!Reset.allowed(true, 0, 1, true));
        assert!(!Top.allowed(false, 2, 3, false));
        assert!(!Bottom.allowed(false, 0, 3, false));
        assert!(Top.allowed(false, 0, 3, false));
    }
}
