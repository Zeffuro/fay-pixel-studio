use super::*;

#[derive(Clone, Copy, Default, PartialEq)]
enum Design {
    #[default]
    Automatic,
    Illustrated,
}

impl Design {
    fn title(self) -> &'static str {
        match self {
            Self::Automatic => "live-design-all",
            Self::Illustrated => "live-design-art",
        }
    }

    fn style(self, key: &str, dutch: bool) -> Style {
        if self == Self::Automatic {
            return Style::default();
        }
        let color = match key {
            "red" => [255, 100, 96],
            "yellow" => [255, 225, 104],
            "added_time" => [255, 155, 114],
            "goal" | "scored_penalty" => [179, 255, 150],
            _ => [243, 245, 250],
        };
        Style {
            template: format!("{} {{extra}}", banner::template::example(key, dutch)),
            banner_color: Some(color),
            speed: Some(28),
            ..Default::default()
        }
    }
}

impl Styles {
    fn replace_message(&mut self, key: &str, mut next: Style) {
        if let Some(old) = self.0.get(key) {
            next.icon = old.icon;
            next.color = old.color;
        }
        if next == Style::default() {
            self.0.remove(key);
        } else {
            self.0.insert(key.into(), next);
        }
    }

    fn with_design(&self, design: Design, dutch: bool) -> Self {
        let mut next = self.clone();
        for key in kinds() {
            if key == "scored_penalty" && !self.0.contains_key(key) {
                continue;
            }
            next.replace_message(key, design.style(key, dutch));
        }
        next
    }

    pub(super) fn designs_ui(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
        key: &'static str,
        preview: &mut Preview<'_>,
    ) {
        let id = ui.make_persistent_id("football-messages");
        let mut pending = ui.data_mut(|d| d.remove_temp::<Design>(id));
        ui.horizontal_wrapped(|ui| {
            let modified = self.0.get(key).is_some_and(|s| {
                *s != Style {
                    icon: s.icon,
                    color: s.color,
                    ..Default::default()
                }
            });
            if ui
                .add_enabled(
                    modified,
                    egui::Button::new(lang.t("live-design-reset")).small(),
                )
                .clicked()
            {
                crate::alert_template::discard(ui, egui::Id::new(("football-template", key)));
                self.replace_message(key, Style::default());
            }
            for design in [Design::Illustrated, Design::Automatic] {
                if design == Design::Illustrated
                    && matches!(preview.mode, PreviewMode::Cards | PreviewMode::Highlights)
                {
                    continue;
                }
                if ui
                    .small_button(format!("{}…", lang.t(design.title())))
                    .clicked()
                {
                    pending = Some(design);
                }
            }
        });
        let Some(design) = pending else { return };
        let next = self.with_design(design, lang.dutch());
        let mut layout = preview.presentation.clone();
        let switch = design == Design::Illustrated && !layout.scrolling();
        if switch {
            layout.show_banners();
        }
        let response = egui::Modal::new(id).show(ui.ctx(), |ui| {
            ui.set_width(440.);
            ui.heading(lang.t(design.title()));
            ui.label(lang.t(&format!("{}-hint", design.title())));
            if switch {
                ui.label(lang.t("live-design-switch"));
            }
            ui.separator();
            ui.strong(label(lang, key));
            let sample = Preview {
                examples: Examples {
                    ready: false,
                    ..preview.examples
                },
                presentation: &mut layout,
                registry: preview.registry,
                size: preview.size,
                mode: preview.mode,
                dwell: preview.dwell,
            };
            sample.draw(ui, lang, &next, key);
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                let apply = ui.button(lang.t("live-design-apply")).clicked();
                if ui.button(lang.t("cancel")).clicked() {
                    ui.close();
                }
                apply
            })
            .inner
        });
        if response.inner {
            for kind in kinds() {
                crate::alert_template::discard(ui, egui::Id::new(("football-template", kind)));
            }
            *self = next;
            *preview.presentation = layout;
        } else if !response.should_close() {
            ui.data_mut(|d| d.insert_temp(id, design));
        }
    }
}

#[cfg(test)]
mod tests;
