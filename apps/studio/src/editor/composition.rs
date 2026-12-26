use super::{Dialog, Editor, Ui, egui};
use crate::i18n::I18n;
use pixel_core::{Transition, TransitionStyle};

fn transition_label(lang: &I18n, style: TransitionStyle) -> String {
    use TransitionStyle::*;
    lang.t(match style {
        Cut => "scene-cut",
        Fade => "scene-fade",
        Wipe => "scene-wipe",
        Dissolve => "scene-dissolve",
    })
}

fn transition_options(ui: &mut Ui, lang: &I18n, value: &mut Transition) {
    use TransitionStyle::*;
    for style in [Cut, Fade, Wipe, Dissolve] {
        ui.selectable_value(&mut value.style, style, transition_label(lang, style));
    }
}

fn duration(ui: &mut Ui, value: &mut Transition) -> egui::Response {
    ui.add(
        egui::DragValue::new(&mut value.duration_ms)
            .range(50..=10_000)
            .speed(10.)
            .suffix(" ms"),
    )
}

pub(super) fn transition(ui: &mut Ui, lang: &I18n, value: &mut Transition) {
    ui.horizontal_wrapped(|ui| {
        ui.weak(lang.t("scene-transition"));
        egui::ComboBox::from_id_salt("transition")
            .selected_text(transition_label(lang, value.style))
            .show_ui(ui, |ui| transition_options(ui, lang, value));
        if value.style != TransitionStyle::Cut {
            duration(ui, value).on_hover_text(lang.t("scene-transition-hint"));
        }
    });
}

impl Editor {
    pub(crate) fn studio_transition(&mut self, ui: &mut Ui) {
        let value = &mut self.settings.defaults.studio_transition;
        let before = *value;
        let mut label = transition_label(&self.lang, value.style);
        if value.active() && ui.available_size_before_wrap().x >= 175. {
            label.push_str(&format!(" · {} ms", value.duration_ms));
        }
        ui.menu_button(format!("{label} ⏷"), |ui| {
            ui.strong(self.lang.t("scene-transition"));
            transition_options(ui, &self.lang, value);
            if value.style != TransitionStyle::Cut {
                ui.separator();
                duration(ui, value);
            }
        })
        .response
        .on_hover_text(self.lang.t("studio-transition-hint"));
        if *value != before {
            self.settings.mark_dirty();
        }
    }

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
