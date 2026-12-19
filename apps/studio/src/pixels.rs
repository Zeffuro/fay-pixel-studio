use crate::{Tab, i18n::I18n, inspector};
use eframe::egui::{self, Color32, Key, Modifiers, Ui, vec2};
use pixel_core::{Layer, Scene};
use pixel_sources::art::{
    Bounds, Clip, Drawing, Frame, MAX_FRAMES, MAX_LAYERS, MAX_PIXELS, MAX_TWEEN,
};
use serde_json::json;
use std::time::{Duration, Instant};

mod aseprite;
mod broadcast;
mod brush;
mod canvas;
mod draft;
mod transform;
use draft::Draft;
mod files;
mod layers;
mod library;
mod placement;
mod preview;
#[cfg(test)]
mod tests;
mod timeline;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tool {
    Pen,
    Erase,
    Fill,
    Select,
    Pick,
}

const TOOLS: [(&str, Tool, Key); 5] = [
    ("art-pen", Tool::Pen, Key::B),
    ("art-erase", Tool::Erase, Key::E),
    ("art-fill", Tool::Fill, Key::G),
    ("art-select", Tool::Select, Key::M),
    ("art-pick", Tool::Pick, Key::I),
];

pub(super) struct Editor {
    pub(crate) project_input: bool,
    scene: String,
    index: Option<usize>,
    original: Layer,
    draft: Draft,
    past: Vec<Draft>,
    future: Vec<Draft>,
    tool: Tool,
    brush_size: u32,
    reveal_frame: bool,
    color: [u8; 3],
    onion: bool,
    playing: Option<Instant>,
    tween: usize,
    drag: Option<canvas::Drag>,
    zoom: u16,
    view: preview::View,
    broadcast: broadcast::Broadcast,
    timing_drag: bool,
    opacity: u8,
    layer_drag: bool,
    editing_name: bool,
    previews: preview::Frames,
    library: library::Library,
    pub(super) error: String,
}

impl crate::Editor {
    pub fn open_drawing(&mut self) {
        self.focus = Some(Tab::Drawing);
        if self.pixels.is_none() {
            if let Some(id) = self.scene_id().map(str::to_owned) {
                let index = self.doc.scenes[&id]
                    .layers
                    .get(self.layer)
                    .filter(|l| l.kind == "pixel-art" && !l.locked)
                    .map(|_| self.layer);
                self.open_pixels(&id, index);
            } else {
                let (w, h) = self.doc.wall().ok().map(|w| w.size()).unwrap_or((64, 16));
                let editor = Editor::new(
                    String::new(),
                    None,
                    Layer::new("pixel-art", json!({"repeat": true})),
                    Clip::blank(w, h),
                );
                self.pixels = Some(editor);
            }
        }
    }
    pub(super) fn open_pixels(&mut self, scene: &str, index: Option<usize>) {
        self.focus = Some(Tab::Drawing);
        if self.pixels.is_some() {
            return;
        }
        let Some(target) = self.doc.scenes.get(scene) else {
            return;
        };
        if index.is_none() && target.layers.len() >= Scene::MAX_LAYERS {
            self.message = self.lang.t("art-unavailable");
            return;
        };
        let original = match index {
            Some(i) => match target.layers.get(i) {
                Some(l) if l.kind == "pixel-art" && !l.locked && l.settings.is_object() => {
                    l.clone()
                }
                _ => return,
            },
            None => Layer::new("pixel-art", json!({"repeat": true})),
        };
        let (w, h) = original
            .size
            .or_else(|| self.doc.wall().ok().map(|w| w.size()))
            .unwrap_or((64, 16));
        let clip = if original.settings["clip"].is_null() {
            Drawing::from(Clip::blank(w, h))
        } else {
            match Drawing::decode(&original.settings["clip"]) {
                Ok(clip) => clip,
                Err(err) => {
                    self.message = err.to_string();
                    return;
                }
            }
        };
        let editor = Editor::new(scene.into(), index, original, clip);
        self.pixels = Some(editor);
    }

    pub(super) fn drawing_ui(&mut self, ui: &mut Ui) {
        let Some(mut edit) = self.pixels.take() else {
            if ui.button(self.lang.t("art-edit")).clicked() {
                self.open_drawing();
            }
            if let Some(id) = self.scene_id().map(str::to_owned)
                && ui.button(self.lang.t("art-new")).clicked()
            {
                self.open_pixels(&id, None);
            }
            self.browse_sprites(ui);
            return;
        };
        let mut cancel = false;
        let mut save = false;
        let size = ui.available_size();
        ui.horizontal_wrapped(|ui| {
            let c = edit.draft.clip();
            ui.weak(format!(
                "{} × {} px    {} ms",
                c.width,
                c.height,
                c.duration_ms()
            ));

            save = ui.button(self.lang.t("art-apply")).clicked();
            cancel = ui.button(self.lang.t("cancel")).clicked();
            self.drawing_output(ui, &mut edit);
        });
        edit.view.options(ui, &self.lang, &mut self.settings);
        edit.view
            .sync(&self.preview.leds, self.grid, &self.settings.defaults);
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("pixel-editor")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                edit.controls(ui, &self.lang);
                edit.sprite_button(ui, &self.lang, &self.doc);
                edit.workspace(ui, (size.y - 270.).clamp(156., 620.), &self.lang);
                edit.timeline(ui, &self.lang);
                edit.library_ui(ui, &self.lang, &mut self.doc);
                edit.files(ui, &self.lang);
                if !edit.error.is_empty() {
                    ui.colored_label(ui.visuals().warn_fg_color, &edit.error);
                }
            });
        if cancel {
            self.focus = Some(Tab::Stage);
            return;
        }
        if save {
            let mut candidate = self.doc.clone();
            let id = if edit.scene.is_empty() {
                candidate.insert_scene(Scene {
                    name: self.lang.t("art-edit"),
                    layers: vec![],
                })
            } else {
                edit.scene.clone()
            };
            let wall = candidate.wall().map(|w| w.size()).unwrap_or((64, 16));
            if let Some(scene) = candidate.scenes.get_mut(&id)
                && let Some(i) = edit.draft.apply(scene, edit.index, &edit.original, wall)
            {
                if !candidate.fits_project_file() {
                    edit.error = self.lang.t("art-project-limit");
                    self.pixels = Some(edit);
                    return;
                }
                self.doc = candidate;
                self.select_library(id);
                self.layer = i;
                self.output = false;
                self.focus = Some(Tab::Stage);
                return;
            }
            edit.error = self.lang.t("art-unavailable");
        }
        self.pixels = Some(edit);
    }
}

impl Editor {
    pub(crate) fn follow_transform(
        &mut self,
        before: &pixel_show::Project,
        after: &pixel_show::Project,
    ) {
        let Some(i) = self.index else { return };
        let (Some(a), Some(b)) = (
            before.scenes.get(&self.scene),
            after.scenes.get(&self.scene),
        ) else {
            return;
        };
        if a.layers.get(i) != Some(&self.original)
            || a.layers.len() != b.layers.len()
            || a.layers[..i] != b.layers[..i]
            || a.layers[i + 1..] != b.layers[i + 1..]
        {
            return;
        }
        let layer = &b.layers[i];
        let old = &mut self.original;
        let previous = (old.origin, old.size, old.crop, old.angle);
        (old.origin, old.size, old.crop, old.angle) =
            (layer.origin, layer.size, layer.crop, layer.angle);
        if old != layer {
            (old.origin, old.size, old.crop, old.angle) = previous;
        } else if previous != (old.origin, old.size, old.crop, old.angle) {
            self.previews.clear();
        }
    }

    fn new(scene: String, index: Option<usize>, original: Layer, clip: impl Into<Drawing>) -> Self {
        Self {
            project_input: false,
            scene,
            index,
            library: library::Library::new(&original.name),
            original,
            draft: Draft::new(clip.into()),
            past: vec![],
            future: vec![],
            tool: Tool::Pen,
            brush_size: 1,
            reveal_frame: false,
            color: [255, 255, 255],
            onion: true,
            playing: None,
            tween: 0,
            drag: None,
            zoom: 100,
            view: Default::default(),
            broadcast: Default::default(),
            opacity: 255,
            editing_name: false,
            layer_drag: false,
            previews: Default::default(),
            timing_drag: false,
            error: String::new(),
        }
    }

    fn checkpoint(&mut self) {
        self.playing = None;
        self.error.clear();
        self.previews.clear();
        self.past.push(self.draft.clone());
        while self.past.len() > 1
            && (self.past.len() > 32
                || self.past.iter().map(Draft::cost).sum::<usize>() > MAX_PIXELS * 3)
        {
            self.past.remove(0);
        }
        self.future.clear();
    }

    fn undo(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.future, &mut self.past)
        } else {
            (&mut self.past, &mut self.future)
        };
        if let Some(step) = from.pop() {
            to.push(std::mem::replace(&mut self.draft, step));
            if self.draft.selection.is_some() {
                self.tool = Tool::Select;
            }
            self.playing = None;
            self.drag = None;
            self.previews.clear();
            self.editing_name = false;
            self.error.clear();
        }
    }

    fn choose_tool(&mut self, tool: Tool) {
        self.tool = tool;
        self.playing = None;
        if tool != Tool::Select {
            self.draft.selection = None;
        }
    }

    fn erase_selection(&mut self) {
        if self.tool == Tool::Select && self.draft.selected() {
            self.checkpoint();
            let frame = self.draft.frame;
            let area = self.draft.selection.take().unwrap();
            self.draft.clip_mut().split(frame, area);
        }
    }

    fn shortcuts(&mut self, ui: &Ui) {
        if self.project_input
            || self.drag.is_some()
            || !ui.is_enabled()
            || egui::Popup::is_any_open(ui.ctx())
            || ui.memory(|m| m.focused().is_some() || m.top_modal_layer().is_some())
        {
            return;
        }
        ui.input_mut(|input| {
            if !input.focused || input.pointer.any_down() {
                return;
            }
            input.events.retain(|event| {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } = *event
                else {
                    return true;
                };
                if modifiers.matches_exact(Modifiers::COMMAND | Modifiers::SHIFT) && key == Key::Z {
                    self.undo(true);
                } else if modifiers.matches_exact(Modifiers::COMMAND)
                    && matches!(key, Key::Z | Key::Y)
                {
                    self.undo(key == Key::Y);
                } else if modifiers.is_none()
                    || (modifiers.matches_exact(Modifiers::SHIFT)
                        && matches!(key, Key::Plus | Key::Equals))
                {
                    match key {
                        Key::Minus | Key::OpenBracket => {
                            self.brush_size = (self.brush_size - 1).max(1)
                        }
                        Key::Plus | Key::Equals | Key::CloseBracket => {
                            self.brush_size = (self.brush_size + 1).min(brush::MAX_SIZE);
                        }
                        Key::Comma | Key::Period => self.step_frame(key == Key::Period),
                        Key::Enter if !repeat => self.toggle_animation(),
                        Key::Delete if self.tool == Tool::Select => self.erase_selection(),
                        _ => {
                            let Some(&(_, tool, _)) = TOOLS.iter().find(|t| t.2 == key) else {
                                return true;
                            };
                            self.choose_tool(tool);
                        }
                    }
                } else {
                    return true;
                }
                false
            });
        });
    }

    fn controls(&mut self, ui: &mut Ui, lang: &I18n) {
        let t = |key| lang.t(key);
        self.shortcuts(ui);
        ui.horizontal_wrapped(|ui| {
            for (key, tool, hotkey) in TOOLS {
                let button = ui.selectable_label(self.tool == tool, t(key));
                let hint = match tool {
                    Tool::Pick => format!("I / {}", t("art-pick-hint")),
                    Tool::Erase => format!("E / {}", t("art-erase-hint")),
                    _ => hotkey.name().to_owned(),
                };
                if button.on_hover_text(hint).clicked() {
                    self.choose_tool(tool);
                }
            }
            ui.separator();
            for (redo, key) in [(false, "undo"), (true, "redo")] {
                let enabled = if redo {
                    !self.future.is_empty()
                } else {
                    !self.past.is_empty()
                };
                let shortcut = |mods, key| {
                    ui.ctx()
                        .format_shortcut(&egui::KeyboardShortcut::new(mods, key))
                };
                let hint = if redo {
                    format!(
                        "{} / {}",
                        shortcut(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z),
                        shortcut(Modifiers::COMMAND, Key::Y)
                    )
                } else {
                    shortcut(Modifiers::COMMAND, Key::Z)
                };
                if ui
                    .add_enabled(enabled, egui::Button::new(t(key)))
                    .on_hover_text(hint)
                    .clicked()
                {
                    self.undo(redo);
                }
            }
            ui.checkbox(&mut self.onion, t("art-onion"));
            self.transform_controls(ui, lang);
        });
        ui.horizontal_wrapped(|ui| {
            ui.allocate_ui(vec2(96., 25.), |ui| {
                if inspector::edit_color(ui, lang, &mut self.color) {
                    self.choose_color_tool();
                }
            });
            ui.label(t("art-size")).on_hover_text(t("art-size-hint"));
            ui.add(
                egui::DragValue::new(&mut self.brush_size)
                    .range(1..=brush::MAX_SIZE)
                    .suffix(" px"),
            )
            .on_hover_text(t("art-size-hint"));
            ui.label(t("art-brush"));
            layers::opacity(ui, &mut self.opacity);
            for [r, g, b] in [
                [255, 255, 255],
                [149, 158, 177],
                [0, 0, 0],
                [244, 45, 68],
                [255, 135, 31],
                [255, 225, 47],
                [96, 236, 40],
                [16, 193, 118],
                [26, 240, 215],
                [30, 166, 255],
                [42, 72, 232],
                [155, 77, 255],
                [255, 66, 163],
            ] {
                let swatch = egui::Button::new("")
                    .fill(Color32::from_rgb(r, g, b))
                    .min_size(vec2(24., 24.));
                if ui.add(swatch).clicked() {
                    self.color = [r, g, b];
                    self.choose_color_tool();
                }
            }
        });
        if self.tool != Tool::Select {
            self.draft.selection = None;
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(self.draft.selected(), |ui| {
                    let copy = ui.button(t("art-copy")).on_hover_text(t("art-drop"));
                    let split = ui
                        .add_enabled(
                            self.draft.drawing.layers.len() < MAX_LAYERS,
                            egui::Button::new(t("art-split")),
                        )
                        .on_hover_text(t("art-drop"));
                    if self.selection_target(ui, copy) {
                        self.change(lang, Draft::copy_next);
                    } else if self.selection_target(ui, split) {
                        self.change(lang, Draft::split);
                    } else if ui.button(t("art-delete")).on_hover_text("Delete").clicked() {
                        self.erase_selection();
                    }
                    ui.label(t("art-tween")).on_hover_text(t("art-tween-hint"));
                    ui.add(
                        egui::DragValue::new(&mut self.tween)
                            .range(0..=MAX_TWEEN)
                            .speed(0.1),
                    );
                });
            });
        }
    }

    fn choose_color_tool(&mut self) {
        self.choose_tool(if self.tool == Tool::Fill {
            Tool::Fill
        } else {
            Tool::Pen
        });
    }

    fn change(&mut self, lang: &I18n, op: impl FnOnce(&mut Draft) -> bool) {
        let mut candidate = self.draft.clone();
        if op(&mut candidate) {
            self.checkpoint();
            self.draft = candidate;
        } else {
            self.error = lang.t("art-limit");
        }
    }
}
