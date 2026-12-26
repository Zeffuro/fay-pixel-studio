#[cfg(test)]
use super::board;
use super::{Fixture, Interrupt, MatchEvent, Options, Palette, Scene, Step, styled_board};
use crate::I18n;
use eframe::egui::{self, Ui};
use pixel_show::Project;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub(in crate::football) enum Secondary {
    #[default]
    Full,
    Brief,
    Silent,
}

pub(super) fn brief(options: &Options, game: &Fixture, events: &[MatchEvent]) -> Vec<Interrupt> {
    let goal = options.goals && events.iter().any(|e| matches!(e, MatchEvent::Goal { .. }));
    let end = options.end && events.contains(&MatchEvent::Final);
    if goal || end {
        let mut board = game.clone();
        board.clock = if end { "FT" } else { "GOAL" }.into();
        vec![Interrupt {
            scene: styled_board(&board, options.visuals.palette),
            duration_ms: 2500,
            slot: None,
        }]
    } else {
        vec![]
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub(super) enum Mode {
    #[default]
    Visuals,
    Board,
    Playlist {
        name: String,
        clips: Vec<(Scene, u64)>,
    },
}

impl Mode {
    fn copy(project: &Project, name: &str) -> Option<Self> {
        // A goal and a phase can arrive together in the eight-step interrupt queue.
        let sequence = pixel_timeline::compile_once(&project.playlists, name).ok()?;
        if !(1..=4).contains(&sequence.items().len()) {
            return None;
        }
        let mut clips = Vec::new();
        let mut remaining = 256 * 1024usize;
        for clip in sequence.items() {
            let scene = project.resolved_scene(&clip.scene_id).ok()?;
            if !(10..=10_000).contains(&clip.duration_ms) {
                return None;
            }
            remaining = remaining.checked_sub(ron::to_string(&scene).ok()?.len())?;
            clips.push((scene.into_owned(), clip.duration_ms));
        }
        Some(Self::Playlist {
            name: name.into(),
            clips,
        })
    }

    pub(super) fn events(
        &self,
        game: &Fixture,
        palette: Option<Palette>,
    ) -> Option<Vec<Interrupt>> {
        match self {
            Self::Visuals => None,
            Self::Board => Some(vec![Interrupt {
                scene: styled_board(game, palette),
                duration_ms: 4000,
                slot: None,
            }]),
            Self::Playlist { clips, .. } => Some(
                clips
                    .iter()
                    .map(|(scene, ms)| {
                        let mut scene = scene.clone();
                        for layer in &mut scene.layers {
                            if layer.kind == crate::football::score::ID {
                                layer.kind = "football.scoreboard".into();
                                layer.settings =
                                    styled_board(game, palette).layers.remove(0).settings;
                            }
                        }
                        Interrupt {
                            scene,
                            duration_ms: *ms,
                            slot: None,
                        }
                    })
                    .collect(),
            ),
        }
    }

    pub(super) fn ui(&mut self, ui: &mut Ui, lang: &I18n, key: &str, project: &Project) -> bool {
        let t = |key| lang.t(key);
        let mut failed = false;
        let selected = match self {
            Self::Visuals => t("live-plan-default"),
            Self::Board => t("live-scoreboard"),
            Self::Playlist { name, .. } => name.clone(),
        };
        egui::ComboBox::from_id_salt(("plan", key))
            .width(150.)
            .selected_text(selected)
            .show_ui(ui, |ui| {
                ui.selectable_value(self, Self::Visuals, t("live-plan-default"));
                ui.selectable_value(self, Self::Board, t("live-scoreboard"));
                ui.separator();
                ui.weak(t("live-copy-playlist"));
                for name in project.playlists.keys() {
                    let selected =
                        matches!(self, Self::Playlist { name: saved, .. } if saved == name);
                    if ui.selectable_label(selected, name).clicked() {
                        if let Some(copy) = Self::copy(project, name) {
                            *self = copy;
                        } else {
                            failed = true;
                        }
                    }
                }
            });
        failed
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub(in crate::football) struct Plan {
    kickoff: Mode,
    goal: Mode,
    half: Mode,
    end: Mode,
}

impl Plan {
    pub(super) fn default_end(&self) -> bool {
        self.end == Mode::Visuals
    }

    pub(super) fn uses_intro(&self) -> bool {
        self.goal == Mode::Visuals
    }

    pub(super) fn events(
        &self,
        step: Step,
        game: &Fixture,
        palette: Option<Palette>,
    ) -> Option<Vec<Interrupt>> {
        match step {
            Step::Intro | Step::Score => &self.goal,
            Step::Kickoff => &self.kickoff,
            Step::Half => &self.half,
            Step::End => &self.end,
        }
        .events(game, palette)
    }
}

impl Options {
    pub(crate) fn visual_checks(&self) -> Vec<(String, Scene)> {
        use super::visuals::Visual;
        let mut scenes = Vec::new();
        let v = &self.visuals;
        for (key, mode, visual) in [
            ("live-intro", &self.plan.goal, &v.intro),
            ("live-after-goal", &self.plan.goal, &v.score),
            ("live-kickoff", &self.plan.kickoff, &v.kickoff),
            ("live-half", &self.plan.half, &v.half),
            ("live-final", &self.plan.end, &v.end),
        ] {
            if matches!(mode, Mode::Visuals) {
                match visual {
                    Visual::Image(path) => {
                        scenes.push((key.into(), Project::media_scene(path.as_ref())))
                    }
                    Visual::Snapshot(scene) => scenes.push((key.into(), scene.clone())),
                    Visual::Studio | Visual::Panel => {}
                }
            }
        }
        let stages = [
            ("live-goals".to_owned(), &self.plan.goal),
            ("live-kickoff".to_owned(), &self.plan.kickoff),
            ("live-half".to_owned(), &self.plan.half),
            ("live-final".to_owned(), &self.plan.end),
        ];
        let events = super::commentary::KINDS.into_iter().filter_map(|key| {
            let mode = self.commentary.plans.get(key)?;
            Some((format!("live-play-{}", key.replace('_', "-")), mode))
        });
        for (key, mode) in stages.into_iter().chain(events) {
            if let Mode::Playlist { clips, .. } = mode {
                scenes.extend(clips.iter().map(|(scene, _)| (key.clone(), scene.clone())));
            }
        }
        scenes
    }

    pub(in crate::football) fn replay_cues(
        &self,
        notice: &pixel_football::live::Notice,
    ) -> (Vec<Interrupt>, Vec<Interrupt>) {
        let game = &notice.game;
        let palette = self.visuals.palette;
        let mut before = Vec::new();
        let mut after = Vec::new();
        match notice.event {
            MatchEvent::Goal { home } => {
                if self.goal_banner(game, home) {
                    if let Some(cues) = self.plan.events(Step::Score, game, palette) {
                        before = cues;
                    } else {
                        before.push(self.visuals.event(Step::Intro, game, None));
                    }
                }
                if self.plan.uses_intro() && self.visuals.score != super::visuals::Visual::Studio {
                    after.push(self.visuals.event(Step::Score, game, None));
                }
            }
            MatchEvent::Detail => {
                if let Some(play) = &notice.detail
                    && let Some(mode) = self
                        .commentary
                        .plans
                        .get(pixel_football::live::category(play))
                {
                    before = mode.events(game, palette).unwrap_or_default();
                }
            }
            phase => {
                let (step, visual) = match phase {
                    MatchEvent::Kickoff => (Step::Kickoff, &self.visuals.kickoff),
                    MatchEvent::HalfTime => (Step::Half, &self.visuals.half),
                    MatchEvent::Final => (Step::End, &self.visuals.end),
                    _ => unreachable!(),
                };
                if let Some(cues) = self.plan.events(step, game, palette) {
                    before = cues;
                } else if *visual != super::visuals::Visual::Studio {
                    before.push(self.visuals.event(step, game, None));
                }
            }
        }
        for cue in before.iter_mut().chain(&mut after) {
            super::super::score::freeze(&mut cue.scene, notice, Default::default(), palette);
        }
        (before, after)
    }

    pub(in crate::football) fn plan_ui(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
        project: &Project,
    ) -> bool {
        let mut failed = false;
        ui.collapsing(lang.t("live-plan"), |ui| {
            ui.weak(lang.t("live-plan-hint"));
            for (key, enabled, mode) in [
                ("live-kickoff", self.kickoff, &mut self.plan.kickoff),
                ("live-goals", self.goals, &mut self.plan.goal),
                ("live-half", self.half, &mut self.plan.half),
                ("live-final", self.end, &mut self.plan.end),
            ] {
                ui.add_enabled_ui(enabled, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let width = ui.available_width();
                        let label = ui.label(lang.t(key));
                        if width >= 280. {
                            ui.add_space((102. - label.rect.width()).max(0.));
                        }
                        failed |= mode.ui(ui, lang, key, project);
                    });
                });
            }
        });
        failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::football::feed::{State, Target, alerts, intro, visuals::Visual};
    use pixel_timeline::{Cue, Playlist, Target as CueTarget};

    fn game() -> Fixture {
        Fixture {
            id: "1".into(),
            home_id: "142".into(),
            home: "FEY".into(),
            away: "AZ".into(),
            home_score: 1,
            live: true,
            ..Default::default()
        }
    }

    #[test]
    fn replay_uses_copied_detail_plan_without_sending_a_live_alert() {
        let mut options = Options::default();
        options.commentary.plans.insert("red".into(), Mode::Playlist {
            name:"Card".into(),
            clips:vec![(Scene {
                name:"Card".into(),
                layers:vec![pixel_core::Layer::new("text",serde_json::json!({
                    "input": "template", "text": "{football.event} {football.player} {football.score}"
                }))]
            },1500)]
        });
        let notice = pixel_football::live::Notice {
            game: game(),
            event: MatchEvent::Detail,
            detail: Some(pixel_football::archive::Event {
                kind: pixel_football::archive::Kind::Red,
                player: "Lee".into(),
                ..Default::default()
            }),
            suppressed: false,
        };
        let (before, after) = options.replay_cues(&notice);
        assert!(after.is_empty());
        assert_eq!(before.len(), 1);
        assert!(before[0].slot.is_none());
        assert_eq!(before[0].scene.layers[0].settings["text"], "red Lee 1-0");
    }

    #[test]
    fn secondary_goal_uses_the_scoring_fixture_in_a_copied_live_layer() {
        let mut scene = board(&game());
        scene.layers[0].kind = crate::football::score::ID.into();
        let mode = Mode::Playlist {
            name: "Goal".into(),
            clips: vec![(scene, 2000)],
        };
        let secondary = Fixture {
            home: "PSV".into(),
            ..game()
        };
        let events = mode.events(&secondary, None).unwrap();
        assert_eq!(events[0].scene.layers[0], board(&secondary).layers[0]);
    }

    #[test]
    fn stage_plan_copies_one_pass_and_respects_disabled_stages_and_own_goals() -> anyhow::Result<()>
    {
        let mut doc = Project::default();
        let mut options = Options {
            target: Some(Target::main_club()),
            club_only: true,
            ..Default::default()
        };
        let game = game();
        let id = doc.add_scene(intro(None).scene, 1500);
        doc.add_scene(board(&game), 3000);
        doc.playlist_mut().looped = true;
        doc.playlists.insert(
            "Nested".into(),
            Playlist {
                items: vec![Cue {
                    target: CueTarget::Playlist("Main".into()),
                    duration_ms: 4000,
                }],
                ..Default::default()
            },
        );
        options.plan.goal = Mode::copy(&doc, "Nested").unwrap();
        options.plan.half = Mode::Board;
        options.visuals.half = Visual::Panel;
        options.visuals.score = Visual::Panel;
        doc.scenes.remove(&id);
        assert!(Mode::copy(&doc, "Nested").is_none());
        assert!(!options.reserve_intro());
        let mut state = State {
            options: ron::from_str(&ron::to_string(&options)?)?,
            ..Default::default()
        };
        assert_eq!(state.options, options);
        let goals = [MatchEvent::Goal { home: true }];
        let batch = state.incoming(&game, &goals, Some(10));
        assert_eq!(batch.len(), 2);
        assert!(batch.iter().all(|e| e.slot.is_none()));
        assert_eq!(batch[0].duration_ms, 1500);
        assert_eq!(batch[1].duration_ms, 2500);
        assert_eq!(batch[0].scene, intro(None).scene);
        let opponent = state.incoming(&game, &[MatchEvent::Goal { home: false }], Some(10));
        assert_eq!(opponent.len(), 1);
        assert_eq!(opponent[0].scene, board(&game));
        let half = state.incoming(&game, &[MatchEvent::HalfTime], None);
        assert_eq!(half[0].scene, board(&game));
        assert_eq!(half[0].duration_ms, 4000);
        state.options.goals = false;
        assert!(state.incoming(&game, &goals, None).is_empty());
        Ok(())
    }

    #[test]
    fn playlist_limits_fit_a_combined_goal_and_phase_without_truncating_the_copy() {
        let mut doc = Project::default();
        assert!(Mode::copy(&doc, "Main").is_none());
        for _ in 0..4 {
            doc.add_scene(intro(None).scene, 10_000);
        }
        let mut options = Options::default();
        options.plan.goal = Mode::copy(&doc, "Main").unwrap();
        options.plan.end = options.plan.goal.clone();
        let events = [MatchEvent::Goal { home: true }, MatchEvent::Final];
        let result = alerts(&options, &game(), &events, Some(10));
        assert_eq!(result.len(), 8);
        assert!(
            result
                .iter()
                .all(|e| e.slot.is_none() && e.duration_ms == 10_000)
        );
        doc.playlist_mut().items[0].duration_ms = 10_001;
        assert!(Mode::copy(&doc, "Main").is_none());
        doc.playlist_mut().items[0].duration_ms = 1000;
        doc.add_scene(intro(None).scene, 1500);
        assert!(Mode::copy(&doc, "Main").is_none());
        doc.playlist_mut().items.truncate(1);
        doc.scenes.get_mut("scene-1").unwrap().name = "x".repeat(256 * 1024);
        assert!(Mode::copy(&doc, "Main").is_none());
    }

    #[test]
    fn short_alerts_only_show_enabled_goals_and_finals() {
        let options = Options {
            goals: false,
            ..Default::default()
        };
        let game = game();
        let events = [
            MatchEvent::Kickoff,
            MatchEvent::Goal { home: true },
            MatchEvent::HalfTime,
        ];
        assert!(brief(&options, &game, &events).is_empty());
        let final_clip = brief(&options, &game, &[MatchEvent::Final]);
        assert_eq!(final_clip.len(), 1);
        assert_eq!(final_clip[0].scene.layers[0].settings["clock"], "FT");
        let goal = brief(&Options::default(), &game, &events);
        assert_eq!(goal[0].scene.layers[0].settings["clock"], "GOAL");
        let finish = [MatchEvent::Goal { home: true }, MatchEvent::Final];
        assert_eq!(brief(&Options::default(), &game, &finish).len(), 1);
    }
}
