use super::{ACTIONS, Deck, actions, named};
use crate::{I18n, Project, inspector};
use eframe::egui::{self, Ui};

impl Deck {
    fn clear_copy_notice(&mut self) {
        if matches!(self.notice, "deck-copied" | "deck-invalid") {
            self.notice = "";
        }
    }

    pub(super) fn pick_button(
        &mut self,
        ui: &mut Ui,
        doc: &Project,
        lang: &I18n,
    ) -> Option<&'static str> {
        let labels: Vec<_> = ACTIONS.iter().map(|(_, key)| lang.t(key)).collect();
        let selected = picker(
            ui,
            lang,
            "deck-action",
            &mut self.action_search,
            Some(self.selected),
            &labels,
        );
        if selected != Some(self.selected) {
            self.clear_copy_notice();
            self.selected = selected?;
            self.target.clear();
            self.target_search.clear();
        }
        let action = ACTIONS[self.selected].0;
        if named(action) {
            let targets = actions::targets(doc, action, lang);
            if targets.is_empty() {
                ui.weak(lang.t("deck-empty"));
                self.clear_copy_notice();
                return None;
            }
            let current = if self.target.is_empty() {
                Some(0)
            } else {
                targets.iter().position(|(id, _)| id == &self.target)
            };
            let labels: Vec<_> = targets.iter().map(|(_, label)| label.as_str()).collect();
            let selected = picker(
                ui,
                lang,
                "deck-target",
                &mut self.target_search,
                current,
                &labels,
            );
            if selected.is_none() || selected != current {
                self.clear_copy_notice();
            }
            self.target.clone_from(&targets[selected?].0);
        }
        Some(action)
    }
}

fn picker(
    ui: &mut Ui,
    lang: &I18n,
    key: &str,
    search: &mut String,
    current: Option<usize>,
    labels: &[impl AsRef<str>],
) -> Option<usize> {
    ui.horizontal(|ui| {
        ui.label(lang.t(key));
        ui.add(
            egui::TextEdit::singleline(search)
                .id_salt(("search", key))
                .hint_text(lang.t("deck-search"))
                .desired_width(f32::INFINITY),
        );
    });
    let query = search.trim().to_lowercase();
    let matches: Vec<_> = labels
        .iter()
        .enumerate()
        .filter(|(_, label)| query.is_empty() || label.as_ref().to_lowercase().contains(&query))
        .map(|(i, _)| i)
        .collect();
    let mut index = matches.iter().position(|&i| Some(i) == current);
    let text = match index {
        Some(i) => labels[matches[i]].as_ref().to_owned(),
        None if matches.is_empty() => lang.t("deck-no-match"),
        None => lang.t("deck-choose"),
    };
    let step = ui
        .add_enabled_ui(!matches.is_empty(), |ui| {
            inspector::stepper(ui, lang, index, matches.len(), |ui, width| {
                egui::ComboBox::from_id_salt(key)
                    .selected_text(&text)
                    .width(width)
                    .truncate()
                    .show_ui(ui, |ui| {
                        for (n, &i) in matches.iter().enumerate() {
                            ui.selectable_value(&mut index, Some(n), labels[i].as_ref());
                        }
                    })
                    .response
                    .on_hover_text(text);
            })
        })
        .inner;
    step.or(index).map(|i| matches[i])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;
    use pixel_core::Scene;

    fn pick(
        ctx: &egui::Context,
        deck: &mut Deck,
        doc: &Project,
        lang: &I18n,
        events: Vec<egui::Event>,
    ) -> Option<&'static str> {
        let mut action = None;
        let _ = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_width(280.);
                action = deck.pick_button(ui, doc, lang);
            },
        );
        action
    }

    fn click<T>(frame: &mut impl FnMut(Vec<egui::Event>) -> T, x: f32, y: f32) -> T {
        let pos = egui::pos2(x, y);
        let press = |pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(pos), press(true)]);
        frame(vec![press(false)])
    }

    #[test]
    fn target_arrows_keep_the_original_scene_ids_after_filtering() {
        let ctx = egui::Context::default();
        let lang = I18n::new(Language::English);
        let mut doc = Project::default();
        for name in ["Day", "Night A", "Sunset", "Night B"] {
            doc.add_scene(
                Scene {
                    name: name.into(),
                    layers: vec![],
                },
                5_000,
            );
        }
        let targets = actions::targets(&doc, "scene", &lang);
        let mut deck = Deck {
            selected: 3,
            target_search: "night".into(),
            ..Default::default()
        };
        let mut frame =
            |events| pick(&ctx, &mut deck, &doc, &lang, events).map(|_| deck.target.clone());
        assert_eq!(frame(vec![]), None);
        for (x, expected) in [(268., 1), (12., 3), (268., 1)] {
            assert_eq!(
                click(&mut frame, x, 85.).as_ref(),
                Some(&targets[expected].0)
            );
        }
    }

    #[test]
    fn dutch_action_arrows_wrap_over_matches_and_reset_the_target() {
        let ctx = egui::Context::default();
        let lang = I18n::new(Language::Dutch);
        let mut doc = Project::default();
        doc.add_scene(
            Scene {
                name: "One".into(),
                layers: vec![],
            },
            5_000,
        );
        let mut deck = Deck {
            selected: 3,
            target: "old".into(),
            target_search: "old".into(),
            action_search: "  AFSPEELLIJST ".into(),
            ..Default::default()
        };
        let mut frame = |events| pick(&ctx, &mut deck, &doc, &lang, events);
        assert_eq!(frame(vec![]), None);
        for (x, expected) in [
            (12., "resume-program"),
            (268., "program-start"),
            (268., "playlist"),
        ] {
            assert_eq!(click(&mut frame, x, 35.), Some(expected));
        }
        assert_eq!(deck.target, "Main");
        assert!(deck.target_search.is_empty());
    }

    #[test]
    fn hidden_or_removed_target_cannot_generate_a_button_for_another_scene() {
        let lang = I18n::new(Language::English);
        let ctx = egui::Context::default();
        let mut doc = Project::default();
        for name in ["Café", "Night"] {
            doc.add_scene(
                Scene {
                    name: name.into(),
                    layers: vec![],
                },
                5_000,
            );
        }
        let mut deck = Deck {
            selected: 3,
            ..Default::default()
        };
        let mut pick = |search: &str, doc: &Project| {
            deck.target_search = search.into();
            let mut action = None;
            let _ = ctx.run_ui(Default::default(), |ui| {
                action = deck.pick_button(ui, doc, &lang)
            });
            action
        };
        assert_eq!(pick("", &doc), Some("scene"));
        assert_eq!(pick("missing", &doc), None);
        assert_eq!(pick("night", &doc), None);
        assert_eq!(pick("CAFÉ", &doc), Some("scene"));
        doc.scenes.retain(|_, scene| scene.name != "Café");
        assert_eq!(pick("", &doc), None);
    }
}
