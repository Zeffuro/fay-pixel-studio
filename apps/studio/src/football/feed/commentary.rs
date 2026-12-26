use super::{Interrupt, InterruptSender, MatchEvent, Snapshot, State, Step, live, plan};
use crate::{
    I18n,
    football::{art, score::Scores},
};
use eframe::egui;
use pixel_football::archive::{Event, Match};
use pixel_show::playback::history::{Decision, History, Ticket};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

pub(super) fn priorities<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[u8; 5], D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        New([u8; 5]),
        Legacy([u8; 4]),
    }
    Ok(match Saved::deserialize(d)? {
        Saved::New(p) => p,
        Saved::Legacy([kick, goal, half, end]) => [kick, goal, half, end, end.saturating_sub(1)],
    })
}

pub(super) const KINDS: [&str; 17] = [
    "red",
    "yellow",
    "substitution",
    "var",
    "miss",
    "penalty",
    "corner",
    "offside",
    "foul",
    "free_kick",
    "shot",
    "save",
    "injury",
    "added_time",
    "extra_time",
    "shootout",
    "other",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(in crate::football) struct Settings {
    scorer: bool,
    seconds: u8,
    pub(super) expiry_seconds: u16,
    pub(in crate::football) enabled: BTreeSet<String>,
    pub(super) plans: BTreeMap<String, plan::Mode>,
    pub(in crate::football) symbols: super::symbols::Styles,
    pub(in crate::football) presentation: super::symbols::Presentation,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            scorer: true,
            seconds: 4,
            expiry_seconds: 30,
            enabled: BTreeSet::new(),
            plans: BTreeMap::new(),
            symbols: Default::default(),
            presentation: Default::default(),
        }
    }
}

fn label(lang: &I18n, key: &str) -> String {
    lang.t(&format!("live-play-{}", key.replace('_', "-")))
}

impl super::Options {
    pub(crate) fn import_stages(&mut self, stages: &BTreeMap<String, bool>) {
        for (key, flag) in [
            ("goal", &mut self.goals),
            ("kickoff", &mut self.kickoff),
            ("half", &mut self.half),
            ("final", &mut self.end),
        ] {
            if let Some(value) = stages.get(key) {
                *flag = *value;
            }
        }
        for kind in KINDS {
            let source = if kind == "miss" { "penalty" } else { kind };
            if let Some(&value) = stages.get(source) {
                if value {
                    self.commentary.enabled.insert(kind.to_owned());
                } else {
                    self.commentary.enabled.remove(kind);
                }
            }
        }
    }
}

impl Settings {
    fn lifetime(&self) -> Duration {
        match self.expiry_seconds {
            0 => Duration::MAX,
            seconds => Duration::from_secs(u64::from(seconds.min(3600))),
        }
    }

    pub(in crate::football) fn ui(
        &mut self,
        ui: &mut egui::Ui,
        lang: &I18n,
        doc: &pixel_show::Project,
        registry: &pixel_core::Registry,
        examples: super::symbols::Examples<'_>,
    ) -> (bool, Option<Interrupt>) {
        let mut failed = false;
        let mut test = None;
        ui.collapsing(lang.t("live-details"), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.scorer, lang.t("live-scorer"));
                ui.label(lang.t("live-card-duration"));
                ui.add(
                    egui::DragValue::new(&mut self.seconds)
                        .range(1..=10)
                        .suffix(" s")
                        .speed(0.1),
                );
            });
            ui.weak(lang.t("live-details-hint"));
            ui.horizontal_wrapped(|ui| {
                ui.label(lang.t("live-queue-expiry"));
                ui.add(
                    egui::DragValue::new(&mut self.expiry_seconds)
                        .range(0..=3600)
                        .suffix(" s")
                        .speed(0.2),
                );
                ui.weak(lang.t("live-queue-keep"));
            });
            self.presentation.ui(ui, lang, true, false);
            self.presentation.lettering.ui(ui, lang);
            test = self.symbols.ui(
                ui,
                lang,
                super::symbols::Preview {
                    examples,
                    presentation: &mut self.presentation,
                    registry,
                    size: doc.wall().map(|w| w.size()).unwrap_or((64, 16)),
                    mode: super::symbols::PreviewMode::Live,
                    dwell: u64::from(self.seconds.clamp(1, 10)) * 1000,
                },
            );
            ui.horizontal_wrapped(|ui| {
                for kind in KINDS {
                    let mut enabled = self.enabled.contains(kind);
                    if ui.checkbox(&mut enabled, label(lang, kind)).changed() {
                        if enabled {
                            self.enabled.insert(kind.into());
                        } else {
                            self.enabled.remove(kind);
                        }
                    }
                }
            });
            if !self.enabled.is_empty() {
                ui.collapsing(lang.t("live-plan"), |ui| {
                    for kind in KINDS.into_iter().filter(|k| self.enabled.contains(*k)) {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(label(lang, kind));
                            let mut mode = self.plans.get(kind).cloned().unwrap_or_default();
                            failed |= mode.ui(ui, lang, kind, doc);
                            if mode == plan::Mode::default() {
                                self.plans.remove(kind);
                            } else {
                                self.plans.insert(kind.into(), mode);
                            }
                        });
                    }
                });
            }
        });
        (failed, test)
    }

    pub(in crate::football) fn card(
        &self,
        game: &live::Fixture,
        detail: Option<&live::Summary>,
        event: &Event,
    ) -> Interrupt {
        let mut data = Match {
            game: game.clone(),
            ..Default::default()
        };
        if let Some(summary) = detail {
            data.players.clone_from(&summary.players);
            if super::symbols::category(event) == "final" {
                data.events.clone_from(&summary.events);
            }
        }
        let duration_ms = u64::from(self.seconds.clamp(1, 10)) * 1000;
        let score = [game.home_score, game.away_score];
        let mut cue = self
            .presentation
            .cue(&self.symbols, &data, event, score, duration_ms, true);
        art::decorate(&mut cue.scene);
        cue
    }
}

type AlertBatch = (Vec<Interrupt>, Ticket, u8, Option<usize>);

impl State {
    pub(super) fn cancel_replay(&self) {
        if let Some(replay) = &self.replay {
            replay.cancel_own();
        }
    }

    pub(super) fn correct_replay(&mut self, current: &live::Fixture) {
        let Some(last) = self
            .report
            .last_goal
            .as_mut()
            .filter(|last| last.id == current.id)
        else {
            return;
        };
        if current.home_score >= last.home_score && current.away_score >= last.away_score {
            return;
        }
        if let Some(replay) = &self.replay {
            replay.cancel_own();
        }
        if (self.last_home && current.home_score < last.home_score)
            || (!self.last_home && current.away_score < last.away_score)
        {
            self.report.last_goal = None;
            self.report.last_card = None;
            self.last_play = None;
            return;
        }
        last.home_score = last.home_score.min(current.home_score);
        last.away_score = last.away_score.min(current.away_score);
        if let Some(play) = &mut self.last_play {
            play.score = Some([last.home_score, last.away_score]);
            self.report.last_card = self.options.commentary.scorer.then(|| {
                self.options
                    .commentary
                    .card(last, self.summary.get(last), play)
            });
        }
    }

    pub(super) fn batch(
        &mut self,
        notice: &live::Notice,
        slot: Option<u8>,
    ) -> (Vec<Interrupt>, u8) {
        let game = &notice.game;
        let secondary = self.secondary(game);
        let mut batch = self.incoming(game, &[notice.event], slot);
        let priority = match notice.event {
            MatchEvent::Goal { .. } => self.options.priority(Step::Score),
            MatchEvent::HalfTime => self.options.priority(Step::Half),
            MatchEvent::Kickoff => self.options.priority(Step::Kickoff),
            MatchEvent::Final => self.options.priority(Step::End),
            MatchEvent::Detail => self.options.priorities[4],
        };
        let settings = &self.options.commentary;
        if matches!(notice.event, MatchEvent::Goal { .. }) {
            self.last_play = notice.detail.clone();
            self.report.last_card = self.scorer_card(game);
            if secondary == plan::Secondary::Full {
                self.insert_scorer(&mut batch, self.report.last_card.clone());
            }
        }
        if !self.muted
            && secondary == plan::Secondary::Full
            && notice.event == MatchEvent::Detail
            && let Some(play) = &notice.detail
        {
            let category = live::category(play);
            if settings.enabled.contains(category) {
                batch = settings
                    .plans
                    .get(category)
                    .and_then(|mode| mode.events(game, self.options.visuals.palette))
                    .unwrap_or_else(|| vec![settings.card(game, self.summary.get(game), play)]);
            }
        }
        if notice.suppressed {
            batch.clear();
        } else if secondary == plan::Secondary::Full
            && !batch.is_empty()
            && let Some(scene) = self.options.conditional_scene(notice)
        {
            batch = vec![scene];
        }
        (
            batch,
            priority.saturating_sub(u8::from(secondary == plan::Secondary::Brief)),
        )
    }

    pub(super) fn repeat_goal(&self, game: &live::Fixture, slot: Option<u8>) -> Vec<Interrupt> {
        let event = MatchEvent::Goal {
            home: self.last_home,
        };
        let mut options = self.options.clone();
        options.goals = true;
        let mut batch = super::alerts(&options, game, &[event], slot);
        self.insert_scorer(&mut batch, self.scorer_card(game));
        let notice = live::Notice {
            game: game.clone(),
            event,
            detail: self.last_play.clone(),
            suppressed: false,
        };
        if let Some(scene) = options.conditional_scene(&notice) {
            batch = vec![scene];
        }
        for cue in &mut batch {
            crate::football::score::freeze(
                &mut cue.scene,
                &notice,
                Default::default(),
                options.visuals.palette,
            );
        }
        batch
    }

    fn scorer_card(&self, game: &live::Fixture) -> Option<Interrupt> {
        let settings = &self.options.commentary;
        if !settings.scorer {
            return None;
        }
        let unnamed = Event {
            kind: pixel_football::archive::Kind::Goal,
            clock: game.clock.clone(),
            period: game.period,
            away: !self.last_home,
            score: Some([game.home_score, game.away_score]),
            ..Default::default()
        };
        let play = self
            .last_play
            .as_ref()
            .or_else(|| settings.presentation.scrolling().then_some(&unnamed))?;
        Some(settings.card(game, self.summary.get(game), play))
    }

    fn insert_scorer(&self, batch: &mut Vec<Interrupt>, card: Option<Interrupt>) {
        if self.options.plan.uses_intro()
            && !batch.is_empty()
            && let Some(card) = card
        {
            batch.insert(batch.len() - 1, card);
        }
    }

    #[cfg(test)]
    pub(super) fn batches(
        &mut self,
        notices: &[live::Notice],
        slot: Option<u8>,
        scores: &Scores,
    ) -> Vec<(Vec<Interrupt>, u8, Option<usize>)> {
        self.tracked_batches(notices, slot, scores, &History::default())
            .into_iter()
            .map(|(batch, _, priority, final_index)| (batch, priority, final_index))
            .collect()
    }

    fn tracked_batches(
        &mut self,
        notices: &[live::Notice],
        slot: Option<u8>,
        scores: &Scores,
        history: &History,
    ) -> Vec<AlertBatch> {
        let mut batches: Vec<AlertBatch> = vec![];
        let mut group: Option<(&str, usize)> = None;
        for (index, notice) in notices.iter().enumerate() {
            let final_index = (notice.event == MatchEvent::Final).then_some(index);
            scores.observe(notice);
            let (mut batch, priority) = self.batch(notice, slot);
            let kind = match notice.event {
                MatchEvent::Goal { .. } => "live-goals",
                MatchEvent::HalfTime => "live-half",
                MatchEvent::Final => "live-final",
                MatchEvent::Kickoff => "live-kickoff",
                MatchEvent::Detail => "match-commentary",
            };
            let ticket = history.track("football", kind);
            if batch.is_empty() {
                ticket.set(Decision::Skipped(if self.muted {
                    "history-filtered"
                } else if notice.suppressed {
                    "history-suppressed"
                } else if self.secondary(&notice.game) == plan::Secondary::Silent {
                    "live-silent"
                } else {
                    "history-disabled"
                }));
                continue;
            }
            for cue in &mut batch {
                crate::football::score::freeze(
                    &mut cue.scene,
                    notice,
                    scores.events_for(&notice.game),
                    self.options.visuals.palette,
                );
            }
            self.report.last_event = Some(
                if matches!(notice.event, MatchEvent::Goal { .. })
                    && batch.len() == 3
                    && self.options.plan.uses_intro()
                {
                    batch[1].scene.name.clone()
                } else {
                    batch.last().unwrap().scene.name.clone()
                },
            );
            if notice.event == MatchEvent::Detail {
                batches.push((batch, ticket, priority, None));
                continue;
            }
            if let Some((id, i)) = group
                && id == notice.game.id.as_str()
            {
                let (previous, first, rank, end) = &mut batches[i];
                let duplicate = batch.len() == 1
                    && batch[0]
                        .scene
                        .layers
                        .first()
                        .is_some_and(|l| l.kind == "football.scoreboard")
                    && previous.last().is_some_and(|p| p.scene == batch[0].scene);
                if duplicate || previous.len() + batch.len() <= 8 {
                    if !duplicate {
                        previous.extend(batch);
                    }
                    if first.origin().kind != kind {
                        first.set_output_kind("live-events");
                    }
                    ticket.set(Decision::Skipped("history-merged"));
                    *rank = (*rank).max(priority);
                    *end = final_index.or(*end);
                    continue;
                }
            }
            group = Some((notice.game.id.as_str(), batches.len()));
            batches.push((batch, ticket, priority, final_index));
        }
        batches
    }

    pub(super) fn dispatch(
        &mut self,
        notices: &[live::Notice],
        player: &InterruptSender,
        status: &Snapshot,
        scores: &Scores,
        now: std::time::Instant,
    ) {
        let mut missed = false;
        self.use_output_size(status);
        let history = player.history().unwrap_or_default();
        for (batch, ticket, priority, index) in self.tracked_batches(
            notices,
            status.event_slots.first().copied(),
            scores,
            &history,
        ) {
            let report = index
                .and_then(|i| self.final_report(&notices[i], now))
                .unwrap_or_default();
            let submitted = player.tracked(ticket.clone()).enqueue_with_report_end(
                status.playback_id,
                batch,
                priority,
                self.options.commentary.lifetime(),
                report,
                self.options.replay_end(),
            );
            if !submitted {
                ticket.set(Decision::Skipped(if status.blanked {
                    "tray-blanked"
                } else if !status.playing {
                    "live-start-output"
                } else {
                    "live-busy"
                }));
                missed = true;
            }
            self.report.missed = missed;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_football::archive::Kind;
    #[test]
    fn queued_match_lifetime_loads_legacy_settings_and_round_trips() {
        let mut settings: Settings = ron::from_str("(seconds:5)").unwrap();
        assert_eq!(settings.lifetime(), Duration::from_secs(30));
        for (seconds, lifetime) in [
            (0, Duration::MAX),
            (60, Duration::from_secs(60)),
            (5000, Duration::from_secs(3600)),
        ] {
            settings.expiry_seconds = seconds;
            let saved = ron::to_string(&settings).unwrap();
            assert_eq!(
                ron::from_str::<Settings>(&saved).unwrap().lifetime(),
                lifetime
            );
        }
    }

    #[test]
    fn unnamed_goal_and_final_keep_the_extra_time_period_in_the_banner() {
        let mut state = State::default();
        state.options.commentary.presentation = ron::from_str("(mode:Ticker)").unwrap();
        state.options.commentary.symbols = serde_json::from_value(serde_json::json!({
            "goal": {"template": "P{period}"}, "final": {"template": "P{periode}"}
        }))
        .unwrap();
        let mut game = live::Fixture {
            period: 3,
            ..Default::default()
        };
        assert_eq!(
            state.scorer_card(&game).unwrap().scene.layers[0].settings["ticker"],
            "P3"
        );
        game.period = 4;
        assert_eq!(
            state.options.phase(Step::End, &game).scene.layers[0].settings["ticker"],
            "P4"
        );
    }

    #[test]
    fn stage_selection_preserves_live_targets_and_current_banner_after_reload() {
        let mut options = super::super::Options {
            enabled: false,
            target: Some(super::super::Target::main_club()),
            ..Default::default()
        };
        let design =
            serde_json::from_value(serde_json::json!({"goal": {"template": "My {score}"}}))
                .unwrap();
        options.commentary.symbols = design;
        let before = options.clone();
        let stages = [
            ("corner".into(), true),
            ("penalty".into(), true),
            ("half".into(), false),
        ]
        .into();
        options.import_stages(&stages);
        assert!(!options.enabled && !options.half && options.end);
        assert_eq!(options.target, before.target);
        assert_eq!(
            options.commentary.enabled,
            BTreeSet::from(["corner".into(), "penalty".into(), "miss".into()])
        );
        assert_eq!(options.commentary.symbols, before.commentary.symbols);
        let saved = ron::to_string(&options).unwrap();
        let mut reloaded: super::super::Options = ron::from_str(&saved).unwrap();
        reloaded.import_stages(&stages);
        assert_eq!(reloaded, options);
    }

    #[test]
    fn opponent_keeps_scorer_without_a_celebration_and_replay_uses_current_style() {
        let mut state = State::default();
        state.options.club_only = true;
        state.options.target = Some(super::super::Target::main_club());
        let game = live::Fixture {
            id: "1".into(),
            home: "AZ".into(),
            home_id: "2".into(),
            away_id: "142".into(),
            home_score: 1,
            ..Default::default()
        };
        let mut goal = live::Notice {
            game: game.clone(),
            event: MatchEvent::Goal { home: true },
            detail: Some(Event {
                kind: Kind::Goal,
                player: "Kim".into(),
                score: Some([1, 0]),
                ..Default::default()
            }),
            suppressed: false,
        };
        let (batch, _) = state.batch(&goal, Some(9));
        assert_eq!(batch.len(), 2);
        assert!(batch.iter().all(|c| c.slot.is_none()));
        assert_eq!(batch[0].scene.layers[0].settings["cards"][0]["name"], "Kim");
        state.options.commentary.scorer = false;
        assert_eq!(state.batch(&goal, None).0.len(), 1);
        state.options.commentary.scorer = true;
        state.options.commentary.presentation = ron::from_str("(mode:Ticker)").unwrap();
        let replay = state.repeat_goal(&game, Some(9));
        assert_eq!(replay.len(), 2);
        assert_eq!(
            replay[0].scene.layers[0].settings["ticker"],
            "GOAL AZ Kim 1-0"
        );
        goal.detail = None;
        let replay = state.batch(&goal, None).0;
        assert_eq!(replay[0].scene.layers[0].settings["ticker"], "GOAL AZ 1-0");
        state.options.club_only = false;
        assert_eq!(state.repeat_goal(&game, Some(9))[0].slot, Some(9));
    }

    #[test]
    fn simultaneous_goal_and_final_keep_one_board_and_muted_finals_still_archive() {
        let mut state = State::default();
        state.options.priorities = [7, 2, 7, 9, 6];
        state.options.archive_finals = true;
        let game = live::Fixture {
            id: "1".into(),
            home_score: 1,
            finished: true,
            ..Default::default()
        };
        let goal = live::Notice {
            game: game.clone(),
            event: MatchEvent::Goal { home: true },
            detail: None,
            suppressed: false,
        };
        let mut end = live::Notice {
            event: MatchEvent::Final,
            ..goal.clone()
        };
        let history = History::default();
        let batches =
            state.tracked_batches(&[goal, end.clone()], None, &Scores::default(), &history);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].0.len(), 2);
        assert_eq!(batches[0].1.origin().kind, "live-events");
        assert_eq!(history.entries()[1].kind, "live-goals");
        assert_eq!((batches[0].2, batches[0].3), (9, Some(1)));
        assert_eq!(state.finals.pop(), Some(game.clone()));
        end.suppressed = true;
        let history = History::default();
        assert!(
            state
                .tracked_batches(&[end], None, &Scores::default(), &history)
                .is_empty()
        );
        assert_eq!(
            history.entries()[0].decision,
            Decision::Skipped("history-suppressed")
        );
        assert_eq!(state.finals, vec![game]);
    }

    #[test]
    fn secondary_playlist_freezes_each_football_token_only_for_its_own_event() {
        let mut state = State::default();
        let scores = Scores::default();
        scores.set(Some(&live::Fixture {
            id: "1".into(),
            ..Default::default()
        }));
        let scene = pixel_core::Scene {
            name: "Event".into(),
            layers: vec![pixel_core::Layer::new(
                "text",
                serde_json::json!({
                    "input": "template",
                    "text": "{football.player} {football.score} {{football.score} {clock.time}"
                }),
            )],
        };
        state.options.commentary.enabled.insert("red".into());
        state.options.commentary.plans.insert(
            "red".into(),
            plan::Mode::Playlist {
                name: "Card".into(),
                clips: vec![(scene, 1500)],
            },
        );
        let notices = ["Kim", "Alex"].map(|name| live::Notice {
            game: live::Fixture {
                id: "2".into(),
                away_score: 2,
                ..Default::default()
            },
            event: MatchEvent::Detail,
            detail: Some(Event {
                kind: Kind::Red,
                player: name.into(),
                ..Default::default()
            }),
            suppressed: false,
        });
        let batches = state.batches(&notices, None, &scores);
        assert_eq!(batches.len(), 2);
        for ((clips, _, _), name) in batches.iter().zip(["Kim", "Alex"]) {
            assert_eq!(
                clips[0].scene.layers[0].settings["text"],
                format!("{name} 0-2 {{{{football.score}} {{clock.time}}")
            );
        }
    }
    #[test]
    fn old_priority_order_loads_with_a_separate_event_priority() {
        let old: super::super::Options = ron::from_str("(priorities:(4,9,5,3))").unwrap();
        assert_eq!(old.priorities, [4, 9, 5, 3, 2]);
        assert_eq!(
            ron::from_str::<super::super::Options>(&ron::to_string(&old).unwrap()).unwrap(),
            old
        );
    }

    #[test]
    fn goal_card_precedes_score_and_opt_in_cards_obey_mute_and_secondary_rules() {
        let mut state = State::default();
        let mut notice = live::Notice {
            suppressed: false,
            game: live::Fixture {
                id: "1".into(),
                live: true,
                home_score: 1,
                ..Default::default()
            },
            event: MatchEvent::Goal { home: true },
            detail: Some(Event {
                kind: Kind::Goal,
                player: "Alex".into(),
                score: Some([1, 0]),
                ..Default::default()
            }),
        };
        let (events, priority) = state.batch(&notice, Some(9));
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].slot, Some(9));
        assert_eq!(
            events[1].scene.layers[0].settings["cards"][0]["name"],
            "Alex"
        );
        assert_eq!(events[2].scene.layers[0].kind, "football.scoreboard");
        assert_eq!(priority, state.options.priorities[1]);
        notice.event = MatchEvent::Detail;
        notice.detail = Some(Event {
            kind: Kind::Red,
            player: "Taylor".into(),
            ..Default::default()
        });
        assert!(state.batch(&notice, None).0.is_empty());
        state.options.commentary.enabled.insert("red".into());
        assert_eq!(state.batch(&notice, None).0.len(), 1);
        state.muted = true;
        assert!(state.batch(&notice, None).0.is_empty());
        state.muted = false;
        state.options.secondary = plan::Secondary::Brief;
        state.report.game = Some(live::Fixture {
            id: "2".into(),
            live: true,
            ..Default::default()
        });
        assert!(state.batch(&notice, None).0.is_empty());
    }
}
