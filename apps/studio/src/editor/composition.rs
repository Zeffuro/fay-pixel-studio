use super::{Dialog, Editor, Ui, egui};
use crate::i18n::I18n;
use pixel_core::{Transition, TransitionStyle};

pub(super) fn transition(ui: &mut Ui, lang: &I18n, value: &mut Transition) {
    use TransitionStyle::*;
    let label = |style| {
        lang.t(match style {
            Cut => "scene-cut",
            Fade => "scene-fade",
            Wipe => "scene-wipe",
            Dissolve => "scene-dissolve",
        })
    };
    ui.horizontal_wrapped(|ui| {
        ui.weak(lang.t("scene-transition"));
        egui::ComboBox::from_id_salt("transition")
            .selected_text(label(value.style))
            .show_ui(ui, |ui| {
                for style in [Cut, Fade, Wipe, Dissolve] {
                    ui.selectable_value(&mut value.style, style, label(style));
                }
            });
        if value.style != Cut {
            ui.add(
                egui::DragValue::new(&mut value.duration_ms)
                    .range(50..=10_000)
                    .speed(10.)
                    .suffix(" ms"),
            )
            .on_hover_text(lang.t("scene-transition-hint"));
        }
    });
}

impl Editor {
    pub(super) fn layer_buttons(&mut self, ui: &mut Ui, id: &str) -> bool {
        let mut target = None;
        let mut source = false;
        ui.horizontal_wrapped(|ui| {
            source = ui
                .button(format!("+ {}", self.lang.t("add-layer")))
                .clicked();
            if self.doc.scenes.len() < 2 {
                return;
            }
            ui.menu_button(format!("+ {}", self.lang.t("scene-component")), |ui| {
                ui.set_max_width(320.);
                ui.weak(self.lang.t("scene-component-hint"));
                egui::ScrollArea::vertical()
                    .max_height(280.)
                    .show(ui, |ui| {
                        for child in self.doc.scene_ids().into_iter().filter(|&key| key != id) {
                            let name = &self.doc.scenes[child].name;
                            if ui.button(format!("{name} · {child}")).clicked() {
                                target = Some(child.to_owned());
                                ui.close();
                            }
                        }
                    });
            });
        });
        if source {
            self.edit_dialog(Dialog::Source(id.into()));
            return true;
        }
        let Some(child) = target else {
            return false;
        };
        if self.doc.add_component(id, &child).is_ok() {
            self.layer = self.doc.scenes[id].layers.len() - 1;
            self.output = false;
            self.focus = Some(crate::Tab::Inspector);
            self.message.clear();
        } else {
            self.message = self.lang.t("scene-component-invalid");
        }
        true
    }
}
