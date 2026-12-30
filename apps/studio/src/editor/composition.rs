use super::{Dialog, Editor, Ui, egui};
use crate::i18n::I18n;
use pixel_core::{Transition, TransitionStyle};

fn transition_label(lang: &I18n, style: TransitionStyle) -> String {
    use TransitionStyle::*;
    let (key, arrow) = match style {
        Cut => return lang.t("scene-cut"),
        Fade => return lang.t("scene-fade"),
        Dissolve => return lang.t("scene-dissolve"),
        Wipe => ("scene-wipe", "→"),
        WipeLeft => ("scene-wipe", "←"),
        WipeUp => ("scene-wipe", "↑"),
        WipeDown => ("scene-wipe", "↓"),
        SlideRight => ("scene-slide", "→"),
        SlideLeft => ("scene-slide", "←"),
        SlideUp => ("scene-slide", "↑"),
        SlideDown => ("scene-slide", "↓"),
    };
    format!("{} {arrow}", lang.t(key))
}

fn transition_options(ui: &mut Ui, lang: &I18n, value: &mut Transition) {
    use TransitionStyle::*;
    for style in [
        Cut, Fade, Dissolve, Wipe, WipeLeft, WipeUp, WipeDown, SlideRight, SlideLeft, SlideUp,
        SlideDown,
    ] {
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
            .height(330.)
            .selected_text(transition_label(lang, value.style))
            .show_ui(ui, |ui| transition_options(ui, lang, value));
        if value.style != TransitionStyle::Cut {
            duration(ui, value).on_hover_text(lang.t("scene-transition-hint"));
        }
    });
}

fn studio_menu(ui: &mut Ui, lang: &I18n, value: &mut Transition) {
    let mut label = transition_label(lang, value.style);
    if value.active() && ui.available_size_before_wrap().x >= 175. {
        label.push_str(&format!(" · {} ms", value.duration_ms));
    }
    ui.menu_button(format!("{label} ⏷"), |ui| {
        ui.strong(lang.t("scene-transition"));
        transition_options(ui, lang, value);
        if value.style != TransitionStyle::Cut {
            ui.separator();
            duration(ui, value);
        }
    })
    .response
    .on_hover_text(lang.t("studio-transition-hint"));
}

impl Editor {
    pub(crate) fn studio_transition(&mut self, ui: &mut Ui) {
        let value = &mut self.settings.defaults.studio_transition;
        let before = *value;
        studio_menu(ui, &self.lang, value);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        i18n::Language,
        test_ui::{primary_click, visible},
    };
    use pixel_core::{Canvas, Layer, Scene};
    use pixel_show::Project;
    use serde_json::json;

    #[test]
    fn playlist_and_studio_pickers_select_independent_directions() {
        let lang = I18n::new(Language::English);
        for (studio, style) in [
            (false, TransitionStyle::WipeLeft),
            (true, TransitionStyle::SlideDown),
        ] {
            let ctx = egui::Context::default();
            let mut playlist = Transition::default();
            let mut take = Transition::default();
            let mut draw = |events| {
                ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        if studio {
                            studio_menu(ui, &lang, &mut take);
                        } else {
                            transition(ui, &lang, &mut playlist);
                        }
                    },
                )
            };
            let first = draw(vec![]);
            for events in primary_click(visible(&first, &lang.t("scene-cut")).unwrap()) {
                draw(events);
            }
            let options = draw(vec![]);
            let choice = visible(&options, &transition_label(&lang, style)).unwrap();
            for events in primary_click(choice) {
                draw(events);
            }
            let (selected, other) = if studio {
                (take, playlist)
            } else {
                (playlist, take)
            };
            assert_eq!(selected.style, style);
            assert_eq!(other, Transition::default());
        }
    }

    #[test]
    fn configured_playlist_moves_in_the_chosen_direction_with_stable_timing() -> anyhow::Result<()>
    {
        let registry = crate::test_ui::registry();
        let mut doc = Project::default();
        for red in [40, 200] {
            doc.add_scene(
                Scene {
                    name: red.to_string(),
                    layers: vec![Layer::new("solid", json!({"color":[red,0,0]}))],
                },
                1_000,
            );
        }
        let mut canvas = Canvas::default();
        for style in [TransitionStyle::SlideUp, TransitionStyle::WipeUp] {
            doc.playlist_mut().transition.style = style;
            let sequence = doc.sequence()?;
            assert_eq!(sequence.duration_ms(), 2_000);
            let scene = doc.prepare_clip(&registry, &sequence, 1)?;
            scene.render(250, &mut canvas);
            let (top, bottom) = canvas.rgb.split_at(canvas.rgb.len() / 2);
            assert!(top.iter().all(|pixel| pixel[0] == 40));
            assert!(bottom.iter().all(|pixel| pixel[0] == 200));
            scene.render(500, &mut canvas);
            assert!(canvas.rgb.iter().all(|pixel| pixel[0] == 200));
        }
        Ok(())
    }
}
