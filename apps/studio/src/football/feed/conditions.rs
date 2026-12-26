use super::{Interrupt, MatchEvent, Options, Scene, live::Notice};
use crate::{I18n, artwork::Action};
use eframe::egui::{self, Ui};
use pixel_football::archive::Kind;
use pixel_show::Project;
use serde::{Deserialize, Serialize};

const LIMIT: usize = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
enum Trigger {
    #[default]
    Goal,
    Red,
    Yellow,
}

impl Trigger {
    fn label(self) -> &'static str {
        match self {
            Self::Goal => "archive-goal",
            Self::Red => "live-play-red",
            Self::Yellow => "live-play-yellow",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Rule {
    enabled: bool,
    trigger: Trigger,
    player: String,
    scene: Option<Scene>,
    seconds: u8,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            enabled: true,
            trigger: Trigger::Goal,
            player: String::new(),
            scene: None,
            seconds: 4,
        }
    }
}

impl Rule {
    pub(super) fn copy_scene(doc: &Project, id: &str) -> Option<Scene> {
        let scene = doc.resolved_scene(id).ok()?;
        (ron::to_string(&scene).ok()?.len() <= 256 * 1024).then(|| scene.into_owned())
    }

    fn matches(&self, trigger: Trigger, name: &str, id: &str) -> bool {
        let player = self.player.trim();
        self.enabled
            && self.trigger == trigger
            && self.scene.is_some()
            && !player.is_empty()
            && if player.bytes().all(|b| b.is_ascii_digit()) {
                player == id
            } else {
                player.to_lowercase() == name.trim().to_lowercase()
            }
    }
}

impl Options {
    pub(crate) fn player_checks(&self) -> impl Iterator<Item = PlayerCheck<'_>> {
        self.conditions
            .iter()
            .take(LIMIT)
            .enumerate()
            .filter_map(|(i, rule)| {
                if !rule.enabled {
                    return None;
                }
                let player = rule.player.trim();
                let earlier = self.conditions[..i]
                    .iter()
                    .position(|other| other.matches(rule.trigger, player, player));
                let active = match rule.trigger {
                    Trigger::Goal => self.goals,
                    Trigger::Red => self.commentary.enabled.contains("red"),
                    Trigger::Yellow => self.commentary.enabled.contains("yellow"),
                };
                Some(PlayerCheck {
                    index: i + 1,
                    trigger: rule.trigger.label(),
                    active,
                    earlier: earlier.map(|n| n + 1),
                    scene: rule.scene.as_ref().filter(|_| !player.is_empty()),
                })
            })
    }

    pub(super) fn conditional_scene(&self, notice: &Notice) -> Option<Interrupt> {
        let play = notice.detail.as_ref()?;
        let trigger = match (notice.event, play.kind) {
            (MatchEvent::Goal { home }, Kind::Goal | Kind::Penalty)
                if home != play.away && self.goal_banner(&notice.game, home) =>
            {
                Trigger::Goal
            }
            (MatchEvent::Detail, Kind::Red) => Trigger::Red,
            (MatchEvent::Detail, Kind::Yellow) => Trigger::Yellow,
            _ => return None,
        };
        let rule = self
            .conditions
            .iter()
            .take(LIMIT)
            .find(|r| r.matches(trigger, &play.player, &play.player_id))?;
        Some(Interrupt {
            scene: rule.scene.clone()?,
            duration_ms: u64::from(rule.seconds.clamp(1, 10)) * 1000,
            slot: None,
        })
    }

    pub(in crate::football) fn condition_ui(&mut self, ui: &mut Ui, lang: &I18n, doc: &Project) {
        let t = |key| lang.t(key);
        ui.collapsing(t("conditions-title"), |ui| {
            ui.weak(t("conditions-hint"));
            let mut remove = None;
            let mut move_up = None;
            let count = self.conditions.len();
            for (i, rule) in self.conditions.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut rule.enabled, t("stream-enable"));
                        if Action::Up.button(ui, 24., i > 0, &t("up")) {
                            move_up = Some(i);
                        }
                        if Action::Down.button(ui, 24., i + 1 < count, &t("down")) {
                            move_up = Some(i + 1);
                        }
                        if ui.small_button(t("remove")).clicked() {
                            remove = Some(i);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        egui::ComboBox::from_id_salt("trigger")
                            .selected_text(t(rule.trigger.label()))
                            .show_ui(ui, |ui| {
                                for trigger in [Trigger::Goal, Trigger::Red, Trigger::Yellow] {
                                    ui.selectable_value(
                                        &mut rule.trigger,
                                        trigger,
                                        t(trigger.label()),
                                    );
                                }
                            });
                        ui.add(
                            egui::TextEdit::singleline(&mut rule.player)
                                .hint_text(t("explorer-search"))
                                .desired_width(180.)
                                .char_limit(80),
                        );
                    });
                    let error = ui.make_persistent_id("copy-failed");
                    ui.horizontal_wrapped(|ui| {
                        let label = rule
                            .scene
                            .as_ref()
                            .map(|s| s.name.clone())
                            .unwrap_or_else(|| t("live-copy-scene"));
                        egui::ComboBox::from_id_salt("copy")
                            .selected_text(label)
                            .width(160.)
                            .show_ui(ui, |ui| {
                                ui.weak(t("live-copy-scene"));
                                for id in doc.scene_ids() {
                                    let scene = &doc.scenes[id];
                                    if ui
                                        .selectable_label(
                                            rule.scene.as_ref() == Some(scene),
                                            &scene.name,
                                        )
                                        .clicked()
                                    {
                                        let copy = Rule::copy_scene(doc, id);
                                        ui.data_mut(|d| d.insert_temp(error, copy.is_none()));
                                        if copy.is_some() {
                                            rule.scene = copy;
                                        }
                                    }
                                }
                            })
                            .response
                            .on_hover_text(t("live-scene-hint"));
                        ui.add(
                            egui::DragValue::new(&mut rule.seconds)
                                .range(1..=10)
                                .suffix(" s"),
                        );
                    });
                    if ui
                        .data_mut(|d| d.get_temp::<bool>(error))
                        .unwrap_or_default()
                    {
                        ui.colored_label(ui.visuals().warn_fg_color, t("conditions-copy-error"));
                    }
                    let stage = match rule.trigger {
                        Trigger::Goal => self.goals,
                        Trigger::Red => self.commentary.enabled.contains("red"),
                        Trigger::Yellow => self.commentary.enabled.contains("yellow"),
                    };
                    if rule.enabled && !stage {
                        ui.colored_label(ui.visuals().warn_fg_color, t("history-disabled"));
                    }
                });
            }
            if let Some(i) = remove {
                self.conditions.remove(i);
            } else if let Some(i) = move_up {
                self.conditions.swap(i - 1, i);
            }
            if ui
                .add_enabled(
                    self.conditions.len() < LIMIT,
                    egui::Button::new(t("conditions-add")),
                )
                .clicked()
            {
                self.conditions.push(Rule::default());
            }
        });
    }
}

pub(crate) struct PlayerCheck<'a> {
    pub index: usize,
    pub trigger: &'static str,
    pub active: bool,
    pub earlier: Option<usize>,
    pub scene: Option<&'a Scene>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::football::{
        feed::{State, Target, plan::Secondary},
        score::Scores,
    };
    use pixel_core::Layer;
    use pixel_football::{archive::Event, live::Fixture};
    use serde_json::json;

    fn rule(player: &str) -> Rule {
        Rule {
            player: player.into(),
            scene: Some(Scene {
                name: player.into(),
                layers: vec![Layer::new(
                    "text",
                    json!({
                        "input":"template", "text":"{football.player} {football.score}"
                    }),
                )],
            }),
            ..Default::default()
        }
    }

    fn goal() -> Notice {
        Notice {
            event: MatchEvent::Goal { home: true },
            suppressed: false,
            detail: Some(Event {
                kind: Kind::Penalty,
                player: "Álex Silva".into(),
                player_id: "17".into(),
                ..Default::default()
            }),
            game: Fixture {
                id: "1".into(),
                home_id: "22".into(),
                home_score: 2,
                away_score: 1,
                live: true,
                ..Default::default()
            },
        }
    }

    #[test]
    fn player_conditions_round_trip_and_freeze_the_first_matching_scene() -> anyhow::Result<()> {
        let mut state = State::default();
        state.options.conditions = vec![rule("7"), rule("17"), rule(" áLEX silva ")];
        state.options = ron::from_str(&ron::to_string(&state.options)?)?;
        let mut notice = goal();
        let batch = state.batches(&[notice.clone()], Some(10), &Scores::default());
        let cues = &batch[0].0;
        assert_eq!(cues.len(), 1);
        assert!(cues[0].slot.is_none());
        assert_eq!(cues[0].scene.name, "17");
        assert_eq!(cues[0].scene.layers[0].settings["text"], "Álex Silva 2-1");
        assert_eq!(
            state.repeat_goal(&notice.game, Some(10))[0].scene,
            cues[0].scene
        );
        notice.detail.as_mut().unwrap().player_id.clear();
        assert_eq!(
            state.options.conditional_scene(&notice).unwrap().scene.name,
            " áLEX silva "
        );
        notice.detail.as_mut().unwrap().kind = Kind::OwnGoal;
        assert!(state.options.conditional_scene(&notice).is_none());
        notice.detail = None;
        assert!(state.options.conditional_scene(&notice).is_none());
        Ok(())
    }

    #[test]
    fn nested_player_scenes_remain_playable_after_project_edits_and_reject_bad_copies()
    -> anyhow::Result<()> {
        let mut project = Project::default();
        let child = project.insert_scene(rule("17").scene.unwrap());
        project
            .scenes
            .get_mut(&child)
            .unwrap()
            .layers
            .push(pixel_core::Layer::new(
                "progress",
                serde_json::json!({"text":"{football.home_score}"}),
            ));
        let parent = project.insert_scene(Scene {
            name: "Scorer".into(),
            layers: vec![],
        });
        project.add_component(&parent, &child)?;
        let mut state = State::default();
        state.options.conditions.push(Rule {
            scene: Rule::copy_scene(&project, &parent),
            ..rule("17")
        });
        project.scenes.get_mut(&child).unwrap().name = "x".repeat(256 * 1024);
        assert!(Rule::copy_scene(&project, &parent).is_none());
        project.scenes.remove(&child);
        assert!(Rule::copy_scene(&project, &parent).is_none());
        let batch = state.batches(&[goal()], None, &Scores::default());
        let nested = batch[0].0[0].scene.layers[0].component.as_ref().unwrap();
        assert_eq!(nested.layers[0].settings["text"], "Álex Silva 2-1");
        assert_eq!(nested.layers[1].settings["text"], "2");
        Ok(())
    }

    #[test]
    fn conditions_cannot_override_suppression_disabled_stages_or_club_filters() {
        let mut state = State::default();
        state.options.conditions = vec![rule("17")];
        let mut notice = goal();
        let run = |state: &mut State, notice: &Notice| {
            state.batches(std::slice::from_ref(notice), None, &Scores::default())
        };
        state.muted = true;
        assert!(run(&mut state, &notice).is_empty());
        state.muted = false;
        notice.suppressed = true;
        assert!(run(&mut state, &notice).is_empty());
        notice.suppressed = false;
        state.options.goals = false;
        assert!(run(&mut state, &notice).is_empty());
        state.options.goals = true;
        state.options.club_only = true;
        state.options.target = Some(Target::main_club());
        assert_ne!(run(&mut state, &notice)[0].0[0].scene.name, "17");
        state.options.club_only = false;
        state.options.secondary = Secondary::Brief;
        state.report.game = Some(Fixture {
            id: "2".into(),
            live: true,
            ..Default::default()
        });
        assert_ne!(run(&mut state, &notice)[0].0[0].scene.name, "17");
        state.report.game = None;
        notice.event = MatchEvent::Detail;
        notice.detail.as_mut().unwrap().kind = Kind::Red;
        state.options.conditions[0].trigger = Trigger::Red;
        assert!(run(&mut state, &notice).is_empty());
        state.options.commentary.enabled.insert("red".into());
        assert_eq!(run(&mut state, &notice)[0].0[0].scene.name, "17");
    }
}
