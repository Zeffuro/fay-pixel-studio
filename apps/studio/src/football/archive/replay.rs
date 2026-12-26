mod report;
pub(super) use report::fit_live_report;

use super::super::{art, feed};
use pixel_football::archive::{Event, Kind, Match, Player};
use pixel_football::{
    cards,
    live::{MatchEvent, Notice},
};
use pixel_show::{Project, playback::Interrupt};
use pixel_timeline::{Cue, Target};

#[derive(Clone, Copy, PartialEq, Default)]
pub(super) enum Mode {
    #[default]
    Highlights,
    Summary,
    Events,
    Lineups,
    Board,
    One,
    Player,
}

#[derive(Clone, Copy, PartialEq, Default)]
pub(super) enum Roster {
    #[default]
    Complete,
    Formations,
    Starters,
}

#[derive(Clone, PartialEq)]
pub(super) struct Options {
    pub board: super::target::Hold,
    pub mode: Mode,
    pub roster: Roster,
    pub away: Option<bool>,
    pub event: usize,
    pub player: usize,
    pub highlight_hidden: std::collections::BTreeSet<&'static str>,
    pub report_hidden: std::collections::BTreeSet<&'static str>,
    pub hidden: std::collections::BTreeSet<&'static str>,
    pub symbols: feed::symbols::Styles,
    pub palette: Option<feed::Palette>,
    pub presentation: feed::symbols::Presentation,
    pub speed: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            board: Default::default(),
            mode: Mode::Highlights,
            roster: Roster::Complete,
            away: None,
            event: 0,
            player: 0,
            highlight_hidden: feed::symbols::highlight_defaults(),
            report_hidden: feed::symbols::highlight_defaults(),
            hidden: Default::default(),
            symbols: Default::default(),
            palette: None,
            presentation: Default::default(),
            speed: 100,
        }
    }
}

impl Options {
    pub fn allows(&self, e: &Event) -> bool {
        let hidden = match self.mode {
            Mode::Events => &self.hidden,
            Mode::Summary => &self.report_hidden,
            _ => &self.highlight_hidden,
        };
        !hidden.contains(feed::symbols::category(e))
    }

    pub fn build(&self, m: &Match) -> Vec<Interrupt> {
        self.styled(m, None)
            .expect("Built-in replay has no custom scenes")
    }

    pub fn styled(&self, m: &Match, settings: Option<&feed::Options>) -> Option<Vec<Interrupt>> {
        let mut budget = 16 * 1024 * 1024usize;
        let mut clips = vec![];
        let g = &m.game;
        let team = |away| if away { &g.away } else { &g.home };
        let palette = settings.and_then(|o| o.visuals.palette).or(self.palette);
        let board = |end: bool| {
            let mut f = g.clone();
            if !end {
                f.home_score = 0;
                f.away_score = 0;
                f.clock = "0'".into();
                f.period = 0;
            } else if f.finished {
                f.clock = "FT".into();
            }
            Interrupt {
                scene: feed::styled_board(&f, palette),
                duration_ms: 2500,
                slot: None,
            }
        };
        let styled = |mut scene, duration_ms| {
            self.presentation.lettering.apply(&mut scene);
            Interrupt {
                scene,
                duration_ms,
                slot: None,
            }
        };
        let event =
            |e: &Event, duration_ms| styled(self.symbols.event(m, e, duration_ms), duration_ms);
        let player = |p: &Player| styled(cards::player(m, p, 2400), 2400);
        let card = |title: &str, body: &str, away: bool, duration_ms| {
            styled(cards::info(m, away, title, body, duration_ms), duration_ms)
        };
        match self.mode {
            Mode::Player => {
                if let Some(p) = m.players.get(self.player) {
                    clips.push(player(p));
                    for [key, v] in &p.stats {
                        clips.push(card(team(p.away), &format!("{key} {v}"), p.away, 2400));
                    }
                    for e in &m.events {
                        if e.participants(&m.players).contains(&Some(self.player)) {
                            clips.push(event(e, 3200));
                        }
                    }
                }
            }
            Mode::Board => {
                let mut score = board(true);
                score.duration_ms = self.board.millis();
                return Some(vec![score]);
            }
            mode => {
                if !matches!(mode, Mode::Lineups | Mode::One) {
                    clips.push(
                        if mode == Mode::Summary && self.presentation.banner_only() {
                            self.result_line(m)
                        } else {
                            board(matches!(mode, Mode::Highlights | Mode::Summary))
                        },
                    );
                }
                if matches!(mode, Mode::Lineups | Mode::Summary) {
                    let show =
                        |away| mode == Mode::Summary || self.away.is_none_or(|side| side == away);
                    for away in [false, true] {
                        let shape = &m.formations[usize::from(away)];
                        if show(away)
                            && !shape.is_empty()
                            && (mode == Mode::Summary || self.roster != Roster::Starters)
                        {
                            if !self.presentation.banner_only() {
                                clips.push(card(team(away), shape, away, 2500));
                            }
                            if self.presentation.scrolling() {
                                clips.push(self.team_line(m, away, shape));
                            }
                        }
                    }
                    if mode == Mode::Summary || self.roster != Roster::Formations {
                        for away in [false, true].into_iter().filter(|&side| show(side)) {
                            let starters = m.players.iter().filter(|p| {
                                p.starter && p.away == away && !p.name.trim().is_empty()
                            });
                            for (i, p) in starters.enumerate() {
                                let mut cue = player(p);
                                if i == 0 {
                                    if self.presentation.scrolling() {
                                        clips.push(self.team_line(m, away, "XI"));
                                    }
                                    let label = format!("XI  {}", p.position);
                                    cue.scene.layers[0].settings["cards"][0]["label"] =
                                        label.trim_end().into();
                                    cue.scene.name =
                                        format!("{} XI  {}", team(away), cue.scene.name);
                                }
                                clips.push(cue);
                            }
                        }
                    }
                }
                if mode != Mode::Lineups {
                    let mut score = [0, 0];
                    let mut events: Vec<_> = feed::symbols::replay_events(m)
                        .filter_map(|(i, e)| {
                            if let Some(next) = e.score {
                                score = next;
                            }
                            let selected = match mode {
                                Mode::One => i == self.event,
                                _ => self.allows(e),
                            };
                            selected.then_some((e, score))
                        })
                        .collect();
                    if mode == Mode::One
                        && events.is_empty()
                        && let Some(e) = m.events.get(self.event)
                    {
                        let score = m.events[..=self.event]
                            .iter()
                            .rev()
                            .find_map(|play| play.score)
                            .unwrap_or_default();
                        events.push((e, score));
                    }
                    if mode == Mode::Events && events.is_empty() {
                        return Some(Vec::new());
                    }
                    if mode == Mode::Highlights {
                        let mut picks: Vec<_> = events
                            .iter()
                            .enumerate()
                            .map(|(i, (e, _))| {
                                (
                                    match e.kind {
                                        _ if e.score.is_some() => 0,
                                        Kind::Red | Kind::Miss | Kind::Var => 1,
                                        Kind::Yellow => 2,
                                        _ => 3,
                                    },
                                    i,
                                )
                            })
                            .collect();
                        picks.sort_unstable();
                        picks.truncate(24.max(picks.partition_point(|(rank, _)| *rank == 0)));
                        picks.sort_by_key(|v| v.1);
                        events = picks.into_iter().map(|(_, i)| events[i]).collect();
                    }
                    let dwell = match mode {
                        Mode::Highlights => 24_000 / events.len().max(1) as u64,
                        Mode::One => 4200,
                        _ => 3600,
                    };
                    for (e, at_score) in events {
                        let mut after = Vec::new();
                        if let Some(options) =
                            settings.filter(|_| matches!(mode, Mode::Events | Mode::One))
                        {
                            let mut game = g.clone();
                            [game.home_score, game.away_score] = at_score;
                            game.clock.clone_from(&e.clock);
                            game.period = e.period;
                            let stage = match feed::symbols::replay_category(m, e) {
                                "kickoff" => MatchEvent::Kickoff,
                                "half" => MatchEvent::HalfTime,
                                "final" => MatchEvent::Final,
                                _ if e.score.is_some() => MatchEvent::Goal { home: !e.away },
                                _ => MatchEvent::Detail,
                            };
                            game.finished = stage == MatchEvent::Final;
                            game.live = !game.finished;
                            if game.finished {
                                game.home_score = g.home_score;
                                game.away_score = g.away_score;
                            }
                            let notice = Notice {
                                game,
                                detail: Some(e.clone()),
                                event: stage,
                                suppressed: false,
                            };
                            let (before, tail) = options.replay_cues(&notice);
                            for cue in before.iter().chain(&tail) {
                                budget = budget
                                    .checked_sub(serde_json::to_vec(&cue.scene).ok()?.len())?;
                            }
                            clips.extend(before);
                            after = tail;
                        }
                        clips.push(if mode == Mode::Highlights {
                            let mut cue = event(e, dwell);
                            cards::compact_highlight(&mut cue.scene);
                            cue
                        } else if mode == Mode::Summary {
                            self.presentation
                                .cue(&self.symbols, m, e, at_score, dwell, false)
                        } else {
                            self.presentation
                                .replay_cue(&self.symbols, m, e, at_score, dwell)
                        });
                        clips.extend(after);
                        if let Some(score) = e.score
                            && mode != Mode::Highlights
                        {
                            let mut f = g.clone();
                            [f.home_score, f.away_score] = score;
                            f.clock = e.clock.clone();
                            let mut scene = feed::styled_board(&f, palette);
                            scene.layers[0].settings["period"] = e.period.into();
                            let duration_ms =
                                if mode != Mode::Summary && self.presentation.scrolling() {
                                    self.presentation.replay_hold_ms()
                                } else {
                                    1800
                                };
                            clips.push(Interrupt {
                                scene,
                                duration_ms,
                                slot: None,
                            });
                        }
                    }
                    if mode == Mode::Summary {
                        self.report_details(m, &mut clips);
                    }
                    if mode == Mode::Highlights && clips.len() == 1 {
                        clips[0].duration_ms = 5000;
                    } else if mode != Mode::One
                        && (mode != Mode::Events || !self.hidden.contains("final"))
                    {
                        clips.push(board(true));
                    }
                }
            }
        }
        if settings.is_some() && clips.len() > pixel_timeline::MAX_CUES {
            return None;
        }
        for cue in &mut clips {
            let minimum = match self.mode {
                Mode::Events | Mode::One => cue.duration_ms.clamp(10, 750),
                _ => 750,
            };
            let original = cue.duration_ms;
            cue.duration_ms = (original * 100 / u64::from(self.speed.clamp(25, 250))).max(minimum);
            if original != cue.duration_ms {
                for layer in &mut cue.scene.layers {
                    if matches!(layer.kind.as_str(), "media" | feed::ALERT_MEDIA)
                        && layer.tempo != 0
                    {
                        let scaled = u64::from(layer.tempo) * original;
                        layer.tempo = ((scaled + cue.duration_ms / 2) / cue.duration_ms)
                            .clamp(1, 1000) as u16;
                    }
                }
            }
            if let Some(layer) = cue.scene.layers.first_mut()
                && layer.kind == cards::ID
            {
                layer.settings["duration_ms"] = cue.duration_ms.into();
                if let Some(card_ms) = layer.settings["card_ms"].as_u64() {
                    layer.settings["card_ms"] = (card_ms * 100
                        / u64::from(self.speed.clamp(25, 250)))
                    .min(cue.duration_ms - 2)
                    .into();
                }
                art::decorate(&mut cue.scene);
            }
        }
        Some(clips)
    }
}

pub(super) fn event_text(e: &Event) -> String {
    let mut parts = vec![];
    if let Some([h, a]) = e.score {
        parts.push(format!("{h}-{a}"));
    }
    for s in [&e.label, &e.player, &e.second, &e.assist] {
        if !s.is_empty() && !parts.contains(s) {
            parts.push(s.clone());
        }
    }
    if let Some(n) = e.announced_minutes() {
        parts.push(format!("+{n} min"));
    }
    if parts.is_empty() {
        parts.push(e.detail.clone());
    }
    parts.join("  ")
}

fn insert_snapshot(doc: &mut Project, mut scene: pixel_core::Scene) -> anyhow::Result<String> {
    for layer in &mut scene.layers {
        if layer.kind == "scene" {
            let child = layer
                .component
                .take()
                .ok_or_else(|| anyhow::anyhow!("Missing replay scene"))?;
            layer.settings = serde_json::json!({"id":insert_snapshot(doc,*child)?});
        }
    }
    Ok(doc.insert_scene(scene))
}

pub(super) fn append(doc: &mut Project, key: &str, clips: &[Interrupt]) -> anyhow::Result<()> {
    anyhow::ensure!(
        !clips.is_empty() && doc.playlists.contains_key(key),
        "Select a playlist and replay"
    );
    let mut candidate = doc.clone();
    for cue in clips {
        let id = insert_snapshot(&mut candidate, cue.scene.clone())?;
        candidate.playlists.get_mut(key).unwrap().items.push(Cue {
            target: Target::Scene(id),
            duration_ms: cue.duration_ms,
        });
    }
    candidate.validate()?;
    anyhow::ensure!(candidate.fits_project_file(), "Project exceeds 8 MiB");
    *doc = candidate;
    Ok(())
}

#[cfg(test)]
mod goal;
#[cfg(test)]
mod participants;
#[cfg(test)]
mod timing;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_import_preserves_frozen_children_when_ids_are_reused() -> anyhow::Result<()> {
        let mut doc = Project::default();
        let child = doc.insert_scene(pixel_core::Scene {
            name: "Original".into(),
            layers: vec![],
        });
        let parent = doc.insert_scene(pixel_core::Scene {
            name: "Goal".into(),
            layers: vec![],
        });
        doc.add_component(&parent, &child)?;
        let mut cue = Interrupt {
            scene: doc.resolved_scene(&parent)?.into_owned(),
            duration_ms: 1200,
            slot: None,
        };
        doc.scenes.get_mut(&child).unwrap().name = "Edited".into();
        let list = doc.selected.clone();
        append(&mut doc, &list, &[cue.clone()])?;
        doc.validate()?;
        let Target::Scene(id) = &doc.playlist().items.last().unwrap().target else {
            panic!()
        };
        let copy = doc.scenes[id].layers[0].component_id().unwrap();
        assert_ne!(copy, child);
        assert_eq!(doc.scenes[copy].name, "Original");
        cue.scene.layers[0].component = None;
        let saved = doc.clone();
        assert!(append(&mut doc, &list, &[cue]).is_err());
        assert!(doc == saved);
        Ok(())
    }

    #[test]
    fn replay_does_not_spoil_extra_time_or_send_excluded_boards() {
        let mut m = Match::default();
        m.game.home_score = 1;
        m.events = vec![
            Event {
                code: "end-regular-time".into(),
                period: 2,
                label: "Premature FT".into(),
                ..Default::default()
            },
            Event {
                kind: Kind::Goal,
                player: "Kim".into(),
                period: 3,
                score: Some([1, 0]),
                ..Default::default()
            },
            Event {
                detail: "Match ends, 1-0".into(),
                period: 4,
                ..Default::default()
            },
        ];
        let mut opt = Options {
            mode: Mode::Events,
            ..Default::default()
        };
        let clips = opt.build(&m);
        assert_eq!(clips.len(), 5);
        assert!(clips[1].scene.name.contains("Kim"));
        opt.hidden.insert("final");
        assert_eq!(opt.build(&m).len(), 3);
        opt.hidden.insert("goal");
        assert!(opt.build(&m).is_empty());
        opt.mode = Mode::One;
        opt.presentation = ron::from_str("(mode:Ticker)").unwrap();
        let clips = opt.build(&m);
        assert_eq!(clips[0].scene.layers[0].settings["ticker"], "90' 0-0");
    }

    #[test]
    fn duplicate_whistles_are_collapsed_but_an_individual_row_remains_playable() {
        let m = Match {
            events: vec![
                Event {
                    code: "end-regular-time".into(),
                    period: 2,
                    ..Default::default()
                },
                Event {
                    detail: "Match ends, 0-0".into(),
                    period: 2,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut opt = Options {
            mode: Mode::Events,
            ..Default::default()
        };
        assert_eq!(opt.build(&m).len(), 3);
        opt.mode = Mode::One;
        opt.event = 1;
        let cards = opt.build(&m);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].scene.layers[0].settings["cards"][0]["label"], "FT");
    }

    #[test]
    fn highlights_and_summary_have_independent_event_selections_and_keep_all_goals() {
        let mut opt = Options::default();
        let mut m = Match {
            events: vec![Event {
                code: "corner-awarded".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(opt.build(&m).len(), 1);
        opt.highlight_hidden.remove("corner");
        assert_eq!(opt.build(&m).len(), 3);
        opt.mode = Mode::Summary;
        assert_eq!(opt.build(&m).len(), 2);
        opt.report_hidden.remove("corner");
        assert_eq!(opt.build(&m).len(), 3);
        opt.highlight_hidden.insert("corner");
        assert_eq!(opt.build(&m).len(), 3);
        opt.mode = Mode::Events;
        assert_eq!(opt.build(&m).len(), 3);
        opt.mode = Mode::Highlights;
        m.events.extend((1..=25).map(|score| Event {
            kind: Kind::Goal,
            score: Some([score, 0]),
            ..Default::default()
        }));
        assert_eq!(opt.build(&m).len(), 27);
    }

    #[test]
    fn replay_uses_historical_score_even_when_goals_are_filtered() {
        let mut m = Match::default();
        m.game.period = 4;
        m.game.home_score = 3;
        m.events = vec![
            Event {
                kind: Kind::Goal,
                score: Some([1, 0]),
                ..Default::default()
            },
            Event {
                code: "halftime".into(),
                clock: "45".into(),
                period: 1,
                ..Default::default()
            },
            Event {
                kind: Kind::Goal,
                score: Some([2, 0]),
                ..Default::default()
            },
        ];
        let mut live = feed::Options::default();
        live.visuals.half = feed::visuals::Visual::Snapshot(pixel_core::Scene {
            name: "Half".into(),
            layers: vec![
                pixel_core::Layer::new(
                    "text",
                    serde_json::json!({
                        "input": "template",
                        "text": "{football.event} {football.score} {football.minute}"
                    }),
                ),
                pixel_core::Layer::new("football.live", serde_json::json!({})),
            ],
        });
        let opt = Options {
            mode: Mode::Events,
            hidden: ["goal"].into(),
            ..Default::default()
        };
        let cues = opt.styled(&m, Some(&live)).unwrap();
        assert_eq!(cues.len(), 4);
        assert_eq!(cues[1].scene.layers[0].settings["text"], "half_time 1-0 45");
        assert_eq!(cues[1].scene.layers[1].settings["period"], 1);
        assert_eq!(cues[3].scene.layers[0].settings["home_score"], 3);
        assert_eq!(opt.build(&m).len(), 3);
        let single = Options {
            mode: Mode::One,
            event: 1,
            ..opt
        };
        let cues = single.styled(&m, Some(&live)).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].scene.layers[0].settings["text"], "half_time 1-0 45");
        let goal = Options { event: 0, ..single }.build(&m);
        assert_eq!(goal.len(), 2);
        assert_eq!(goal[1].scene.layers[0].settings["home_score"], 1);
    }

    #[test]
    fn full_replay_uses_own_teams_intro_and_freezes_the_score_for_each_goal() {
        let mut m = Match::default();
        m.game.home_id = "142".into();
        m.game.away_id = "3".into();
        m.events = vec![
            Event {
                kind: Kind::Goal,
                score: Some([0, 1]),
                away: true,
                ..Default::default()
            },
            Event {
                kind: Kind::Goal,
                score: Some([1, 1]),
                player: "Kim".into(),
                ..Default::default()
            },
        ];
        let mut settings = feed::Options::default();
        settings.target = Some(feed::Target::main_club());
        settings.club_only = true;
        settings.visuals.intro = feed::visuals::Visual::Snapshot(pixel_core::Scene {
            name: "Club intro".into(),
            layers: vec![pixel_core::Layer::new(
                "text",
                serde_json::json!({
                    "input": "template",
                    "text": "{football.player} {football.score}"
                }),
            )],
        });
        let clips = Options {
            mode: Mode::Events,
            ..Default::default()
        }
        .styled(&m, Some(&settings))
        .unwrap();
        assert_eq!(clips.len(), 7);
        assert_eq!(clips[2].scene.layers[0].settings["away_score"], 1);
        assert_eq!(clips[3].scene.layers[0].settings["text"], "Kim 1-1");
        assert!(clips.iter().all(|c| c.slot.is_none()));
    }

    #[test]
    fn short_replay_keeps_late_goals_and_shares_the_event_budget() {
        let mut m = Match::default();
        m.game.home_score = 1;
        m.game.finished = true;
        let options = Options::default();
        let empty = options.build(&m);
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0].duration_ms, 5000);
        m.events = (1..=28)
            .map(|minute| Event {
                clock: format!("{minute}'"),
                kind: Kind::Yellow,
                ..Default::default()
            })
            .collect();
        m.events.push(Event {
            clock: "89'".into(),
            kind: Kind::Goal,
            player: "Lee".into(),
            score: Some([1, 0]),
            ..Default::default()
        });
        let clips = options.build(&m);
        assert_eq!(clips.len(), 26);
        assert_eq!(clips[0].scene.layers[0].settings["home_score"], 1);
        assert_eq!(
            clips[24].scene.layers[0].settings["cards"][0]["clock"],
            "89'"
        );
        assert_eq!(clips.iter().map(|cue| cue.duration_ms).sum::<u64>(), 29_000);
    }

    #[test]
    fn single_substitution_uses_scaled_cue_time_for_both_players() {
        let e = Event {
            kind: Kind::Substitution,
            player: "A".into(),
            second: "B".into(),
            ..Default::default()
        };
        let m = Match {
            events: vec![e],
            ..Default::default()
        };
        let clips = Options {
            mode: Mode::One,
            speed: 200,
            ..Default::default()
        }
        .build(&m);
        let settings = &clips[0].scene.layers[0].settings;
        assert_eq!(clips[0].duration_ms, 2100);
        assert_eq!(settings["duration_ms"], 2100);
        assert_eq!(settings["cards"][0]["name"], "B");
        assert_eq!(settings["cards"][1]["name"], "A");
    }
}
