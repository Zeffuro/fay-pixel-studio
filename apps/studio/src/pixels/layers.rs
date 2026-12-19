use super::*;
use crate::artwork::Action;

pub(super) fn opacity(ui: &mut Ui, alpha: &mut u8) -> egui::Response {
    let mut percent = (f32::from(*alpha) * 100. / 255.).round() as u8;
    let change = ui.add(
        egui::DragValue::new(&mut percent)
            .range(0..=100)
            .suffix("%"),
    );
    if change.changed() {
        *alpha = (f32::from(percent) * 255. / 100.).round() as u8;
    }
    change
}

impl Editor {
    pub(super) fn workspace(&mut self, ui: &mut Ui, height: f32, lang: &I18n) {
        let width = ui.available_width();
        if width >= 580. {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(width - 218.);
                    self.canvas(ui, height, lang);
                });
                ui.add_space(6.);
                ui.vertical(|ui| {
                    ui.set_width(194.);
                    self.layers(ui, height, lang);
                });
            });
        } else {
            self.canvas(ui, height, lang);
            let count = self.draft.drawing.layers.len();
            egui::CollapsingHeader::new(format!("{} ({count})", lang.t("layers")))
                .id_salt("drawing-layers")
                .default_open(count > 1)
                .show(ui, |ui| self.layers(ui, 255., lang));
        }
    }

    fn layers(&mut self, ui: &mut Ui, height: f32, lang: &I18n) {
        let t = |key| lang.t(key);
        let count = self.draft.drawing.layers.len();
        let active = self.draft.active;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            ui.strong(t("layers"));
            if ui
                .add_enabled(count < MAX_LAYERS, egui::Button::new("+"))
                .on_hover_text(t("art-add-layer"))
                .clicked()
            {
                self.change(lang, |d| d.add_layer(false));
            } else if Action::Copy.button(ui, 23., count < MAX_LAYERS, &t("duplicate")) {
                self.change(lang, |d| d.add_layer(true));
            } else if Action::Up.button(ui, 23., active + 1 < count, &t("up")) {
                self.reorder(active + 1);
            } else if Action::Down.button(ui, 23., active > 0, &t("down")) {
                self.reorder(active - 1);
            } else if Action::Remove.button(ui, 23., count > 1, &t("remove")) {
                self.checkpoint();
                self.draft.drawing.layers.remove(active);
                self.draft.select(active.min(count - 2));
            }
        });
        let count = self.draft.drawing.layers.len();
        egui::ScrollArea::vertical()
            .id_salt("art-stack")
            .max_height((height - 105.).max(60.))
            .show(ui, |ui| {
                for index in (0..count).rev() {
                    ui.horizontal(|ui| {
                        let mut visible = self.draft.drawing.layers[index].1;
                        if ui
                            .checkbox(&mut visible, "")
                            .on_hover_text(t("visible"))
                            .changed()
                        {
                            self.checkpoint();
                            self.draft.drawing.layers[index].1 = visible;
                            if !visible && index == self.draft.active {
                                self.draft.selection = None;
                            }
                        }
                        let name = &self.draft.drawing.layers[index].0;
                        let title = if name.trim().is_empty() {
                            format!("{} {}", t("art-layer"), index + 1)
                        } else {
                            name.clone()
                        };
                        let button =
                            egui::Button::selectable(index == self.draft.active, &title).truncate();
                        if ui
                            .add_sized([ui.available_width(), 23.], button)
                            .on_hover_text(title)
                            .clicked()
                        {
                            self.draft.select(index);
                            self.playing = None;
                            self.editing_name = false;
                        }
                    });
                }
            });
        let index = self.draft.active;
        let mut name = self.draft.drawing.layers[index].0.clone();
        let edit = ui.add(
            egui::TextEdit::singleline(&mut name)
                .id_salt(("drawing-name", index))
                .char_limit(128)
                .hint_text(t("layer-rename")),
        );
        if edit.changed() {
            if !self.editing_name {
                self.checkpoint();
            }
            self.draft.drawing.layers[index].0 = name;
            self.editing_name = true;
        }
        if !edit.has_focus() {
            self.editing_name = false;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(t("art-opacity"));
            let mut alpha = self.draft.drawing.layers[index].2;
            let change = opacity(ui, &mut alpha);
            if change.changed() {
                if !self.layer_drag {
                    self.checkpoint();
                }
                self.layer_drag = change.dragged();
                self.draft.drawing.layers[index].2 = alpha;
                self.previews.clear();
            }
            if !change.dragged() {
                self.layer_drag = false;
            }
        });
        if count > 1 {
            ui.checkbox(&mut self.draft.separate, t("art-separate"))
                .on_hover_text(t("art-separate-hint"));
        }
    }

    pub(super) fn reorder(&mut self, to: usize) {
        self.checkpoint();
        self.draft.drawing.layers.swap(self.draft.active, to);
        self.draft.select(to);
    }
}
