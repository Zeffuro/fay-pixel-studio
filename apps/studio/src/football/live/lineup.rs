use super::{Editor, Fixture, I18n, INK, Interrupt, Leds, Scene, Tab, Ui, egui, feed};
use pixel_core::{Canvas, PreparedScene, Registry};
use pixel_show::Project;
use std::time::{Duration, Instant};

mod rehearsal;

pub(super) enum Action {
    Live(bool, Option<usize>),
    Rehearse(Vec<(Scene, u64)>),
}

pub(super) fn clips(
    game: &Fixture,
    sides: &[pixel_football::live::Lineup; 2],
    players: bool,
    side: Option<usize>,
    lettering: feed::Lettering,
) -> Vec<(Scene, u64)> {
    let mut clips = pixel_football::lineup::clips(game, sides, players, side);
    for (scene, _) in &mut clips {
        lettering.apply(scene);
        crate::football::art::decorate(scene);
    }
    clips
}

struct Preview {
    game_id: String,
    start: Instant,
    clips: Vec<(Scene, u64)>,
    cached: Option<(usize, PreparedScene)>,
}

impl Preview {
    fn frame(
        &mut self,
        registry: &Registry,
        game: &Fixture,
        size: (u32, u32),
        canvas: &mut Canvas,
    ) -> bool {
        if game.id != self.game_id {
            return false;
        }
        let mut ms = self.start.elapsed().as_millis() as u64;
        for (i, (scene, duration)) in self.clips.iter().enumerate() {
            if ms < *duration {
                if self
                    .cached
                    .as_ref()
                    .is_none_or(|(index, source)| *index != i || source.size() != size)
                {
                    self.cached = scene.prepare(registry, size).ok().map(|source| (i, source));
                }
                let Some((_, source)) = &self.cached else {
                    return false;
                };
                source.render(ms, canvas);
                return true;
            }
            ms -= duration;
        }
        false
    }
}

#[derive(Default)]
pub(super) struct Controls {
    thumbnails: crate::football::rows::Thumbnails,
    board: Option<(Scene, PreparedScene)>,
    output: bool,
    side: Option<usize>,
    preview: Option<Preview>,
    rehearsal: Option<rehearsal::Rehearsal>,
}

impl Controls {
    fn close_rehearsal(&mut self) {
        self.rehearsal = None;
        self.output = false;
        self.preview = None;
        self.side = None;
    }

    pub fn needs_preview(&mut self, report: &feed::Report, options: &feed::Options) -> bool {
        if let Some(rehearsal) = &self.rehearsal
            && (rehearsal.target != options.target || rehearsal::published(report).is_some())
        {
            self.close_rehearsal();
        }
        (options.target.is_some() && report.game.is_some()) || self.preview.is_some()
    }

    pub fn draw(
        &mut self,
        ui: &mut Ui,
        registry: &Registry,
        game: Option<&Fixture>,
        size: (u32, u32),
        leds: &mut Leds,
        palette: Option<feed::Palette>,
    ) {
        let mut canvas = Canvas::default();
        let sample = self.rehearsal.as_ref().map(|r| &r.sample.game);
        let active = self.preview.as_mut().is_some_and(|p| {
            sample
                .filter(|s| s.id == p.game_id)
                .or(game)
                .is_some_and(|source| p.frame(registry, source, size, &mut canvas))
        });
        if active {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        } else {
            self.preview = None;
            let Some(game) = game else { return };
            let scene = feed::styled_board(game, palette);
            if self
                .board
                .as_ref()
                .is_none_or(|(last, board)| last != &scene || board.size() != size)
            {
                self.board = scene
                    .prepare(registry, size)
                    .ok()
                    .map(|board| (scene, board));
            }
            let Some((_, board)) = &self.board else {
                return;
            };
            board.render(0, &mut canvas);
        }
        let dimensions = egui::vec2(size.0 as f32, size.1 as f32);
        let pitch =
            ((ui.available_width() - 8.).clamp(12., 336.) / dimensions.x).min(155. / dimensions.y);
        let (rect, _) = ui.allocate_exact_size(
            dimensions * pitch + egui::Vec2::splat(8.),
            egui::Sense::hover(),
        );
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4., INK);
        leds.draw(&painter, rect.shrink(4.), size.0 as usize, &canvas.rgb);
    }

    pub(super) fn recent(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
        game: &Fixture,
        summary: &pixel_football::live::Summary,
        options: &feed::Options,
    ) {
        ui.strong(lang.t("live-history"));
        let height = crate::football::rows::row_height(ui) + ui.spacing().item_spacing.y;
        egui::ScrollArea::vertical()
            .id_salt(("recent-plays", &game.id))
            .max_height(3. * height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (index, play) in summary.events.iter().enumerate().rev().take(15) {
                    let row = crate::football::rows::EventRow::new(
                        lang,
                        game,
                        &summary.players,
                        play,
                        feed::symbols::event_category(&summary.events, play),
                    );
                    let fallback = play
                        .id
                        .is_empty()
                        .then_some((index, &play.clock, &play.detail));
                    let key = (&game.id, &play.id, play.kind, fallback);
                    if ui
                        .push_id(key, |ui| {
                            row.show(ui, &mut self.thumbnails, options.icons(), false)
                        })
                        .inner
                        .clicked()
                    {
                        let card = history_card(options, game, summary, index);
                        self.preview = Some(Preview {
                            game_id: game.id.clone(),
                            start: Instant::now(),
                            clips: vec![(card.scene, card.duration_ms)],
                            cached: None,
                        });
                    }
                }
            });
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
        report: &feed::Report,
        options: &feed::Options,
        ready: bool,
    ) -> Option<Action> {
        let t = |key| lang.t(key);
        ui.strong(t("lineup-title"));
        let offline = self.rehearsal.is_some();
        let (game, sides) = if let Some(live) = rehearsal::published(report) {
            live
        } else if let Some(rehearsal) = &mut self.rehearsal {
            if ui.small_button(t("lineup-close")).clicked() {
                self.close_rehearsal();
                return None;
            }
            let sample = rehearsal.ready(ui, lang)?;
            (&sample.game, &sample.sides)
        } else {
            if self.preview.is_some() && ui.small_button(t("football-score")).clicked() {
                self.preview = None;
            }
            ui.weak(t(if report.game.is_none() {
                "lineup-follow"
            } else if report.lineups.is_none() {
                "lineup-loading"
            } else if matches!(report.lineups, Some(Err(()))) {
                "lineup-failed"
            } else {
                "lineup-unavailable"
            }));
            if ui.button(t("lineup-rehearse")).clicked() {
                self.output = false;
                self.side = None;
                self.rehearsal = Some(rehearsal::Rehearsal::new(options.target.clone(), lang));
            }
            return None;
        };
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.side, None, t("lineup-both"));
            for (i, team) in [&game.home, &game.away].iter().enumerate() {
                let lineup = &sides[i];
                let side = t(if i == 0 {
                    "football-side-home"
                } else {
                    "football-side-away"
                });
                let title = format!("{side} · {team}  {}", lineup.formation);
                let label = ui.selectable_value(&mut self.side, Some(i), title.trim_end());
                if !lineup.starters.is_empty() {
                    label.on_hover_text(
                        lineup
                            .starters
                            .iter()
                            .map(|p| format!("{} {}", p.number, p.name).trim_start().to_owned())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
            }
        });
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.output, false, t("football-local"));
            ui.selectable_value(
                &mut self.output,
                true,
                t(if offline {
                    "lineup-test-output"
                } else {
                    "lineup-output"
                }),
            )
            .on_hover_text(t("lineup-hint"));
        });
        ui.horizontal_wrapped(|ui| {
            for (players, key) in [(false, "lineup-formations"), (true, "lineup-starters")] {
                let available = sides.iter().enumerate().any(|(i, s)| {
                    self.side.is_none_or(|index| i == index)
                        && if players {
                            !s.starters.is_empty()
                        } else {
                            !s.formation.is_empty()
                        }
                });
                let button = ui.add_enabled(
                    available && (!self.output || ready),
                    egui::Button::new(t(key)),
                );
                if !available {
                    button.on_disabled_hover_text(t("lineup-unavailable"));
                } else if button.clicked() {
                    if self.output {
                        self.preview = None;
                        action = Some(if offline {
                            Action::Rehearse(clips(
                                game,
                                sides,
                                players,
                                self.side,
                                report.lettering,
                            ))
                        } else {
                            Action::Live(players, self.side)
                        });
                    } else {
                        self.preview = Some(Preview {
                            game_id: game.id.clone(),
                            start: Instant::now(),
                            clips: clips(game, sides, players, self.side, report.lettering),
                            cached: None,
                        });
                    }
                }
            }
            if self.preview.is_some()
                && ui
                    .small_button(t(if offline { "stop" } else { "football-score" }))
                    .clicked()
            {
                self.preview = None;
            }
        });
        if sides.iter().enumerate().any(|(i, s)| {
            self.side.is_none_or(|index| i == index)
                && (s.starters.len() != 11 || s.formation.is_empty())
        }) {
            ui.weak(t("lineup-partial"));
        }
        action
    }
}

fn history_card(
    options: &feed::Options,
    game: &Fixture,
    summary: &pixel_football::live::Summary,
    index: usize,
) -> Interrupt {
    let mut at = game.clone();
    [at.home_score, at.away_score] = summary.events[..=index]
        .iter()
        .rev()
        .find_map(|e| e.score)
        .unwrap_or_default();
    let play = &summary.events[index];
    at.clock.clone_from(&play.clock);
    options.commentary.card(&at, Some(summary), play)
}

fn program(doc: &Project, clips: Vec<(Scene, u64)>) -> Project {
    let mut temporary = doc.clone();
    *temporary.playlist_mut() = Default::default();
    for (scene, duration) in clips {
        temporary.add_scene(scene, duration);
    }
    temporary
}

impl Editor {
    pub fn show_lineup(&mut self, players: bool) -> bool {
        let report = self.live_match.feed.report();
        let shown = self.play_lineup(&report, Action::Live(players, None));
        if !shown {
            self.open_football(crate::football::Page::Live);
            self.message = self.lang.t("deck-lineup-setup");
        }
        shown
    }

    pub(super) fn play_lineup(&mut self, report: &feed::Report, request: Action) -> bool {
        if !self.live_match.options.enabled || self.busy() {
            return false;
        }
        let (clips, live) = match request {
            Action::Live(players, side) => {
                let (Some(game), Some(Ok(sides))) = (&report.game, &report.lineups) else {
                    return false;
                };
                (
                    clips(game, sides, players, side, report.lettering),
                    Some(sides),
                )
            }
            Action::Rehearse(clips) => (clips, None),
        };
        let status = self.player.status();
        if clips.is_empty()
            || status.paused
            || status.uploading
            || status.playing != self.snapshot.playing
        {
            return false;
        }
        if status.playing {
            let events = clips
                .into_iter()
                .map(|(scene, duration_ms)| Interrupt {
                    scene,
                    duration_ms,
                    slot: None,
                })
                .collect();
            let accepted = if let Some(sides) = live {
                self.live_match.feed.play_lineup(&status, sides, events)
            } else {
                self.live_match.feed.rehearse(&status, events)
            };
            if !accepted {
                return false;
            }
        } else {
            if let Some(sides) = live {
                let Some(Ok(current)) = self.live_match.feed.report().lineups else {
                    return false;
                };
                if !std::sync::Arc::ptr_eq(&current, sides) {
                    return false;
                }
            }
            let project = program(&self.doc, clips);
            if self.has_display() {
                return self.play_temporary(project);
            }
            let timeline = crate::preview::Timeline::new(&project);
            if let Err(e) = self.player.play(project, vec![]) {
                self.message = e.to_string();
                return false;
            }
            self.running = timeline;
        }
        self.output = true;
        self.focus = Some(Tab::Stage);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_football::live::{Lineup, Starter};

    fn teams() -> (Fixture, [Lineup; 2]) {
        let game = Fixture {
            id: "705449".into(),
            home: "AZ".into(),
            away: "FEY".into(),
            ..Default::default()
        };
        let starters = (1..=11)
            .map(|i| Starter {
                id: i.to_string(),
                number: i.to_string(),
                name: format!("F. van den Berg {i}"),
            })
            .collect::<Vec<_>>();
        (
            game,
            [
                Lineup {
                    formation: "4-3-3".into(),
                    starters: starters.clone(),
                },
                Lineup {
                    formation: "4-2-3-1".into(),
                    starters,
                },
            ],
        )
    }

    #[test]
    fn history_uses_selected_score_and_distinguishes_extra_time_from_full_time() {
        use pixel_football::archive::{Event, Kind};
        use serde_json::json;
        let (mut game, _) = teams();
        game.home_score = 1;
        let summary = pixel_football::live::Summary {
            events: vec![
                Event {
                    kind: Kind::Yellow,
                    player: "Kim".into(),
                    period: 1,
                    clock: "14'".into(),
                    ..Default::default()
                },
                Event {
                    code: "end-regular-time".into(),
                    period: 2,
                    clock: "90'".into(),
                    ..Default::default()
                },
                Event {
                    kind: Kind::Goal,
                    player: "Lee".into(),
                    score: Some([1, 0]),
                    period: 3,
                    clock: "95'".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut options = feed::Options::default();
        options.commentary = serde_json::from_value(json!({
            "presentation": {
                "mode": "Ticker",
                "lettering": {"banner_font": "medium", "banner_size": 7}
            },
            "symbols": {
                "yellow": {"template": "{clock} {score}"},
                "extra_time": {"template": "ET {score}"},
                "goal": {"template": "{player} {score}"}
            }
        }))
        .unwrap();
        for (index, label) in ["14' 0-0", "ET 0-0", "Lee 1-0"].into_iter().enumerate() {
            let cue = history_card(&options, &game, &summary, index);
            let v = &cue.scene.layers[0].settings;
            assert_eq!(v["ticker"], label);
            assert_eq!(v["banner_font"], "medium");
            assert_eq!(v["banner_size"], 7);
            assert_eq!(
                cue.duration_ms,
                pixel_football::cards::ticker_ms(v, 38).min(10_000)
            );
        }
    }

    #[test]
    fn lineup_program_keeps_all_starters_and_encodes_every_clip_for_both_panels()
    -> anyhow::Result<()> {
        let (game, teams) = teams();
        let mut registry = Registry::default();
        pixel_football::register(&mut registry)?;
        let mut doc = Project::default();
        let original = doc.add_scene(feed::board(&game), 5000);
        doc.playlist_mut().looped = true;
        for (w, h) in [(64, 16), (32, 32)] {
            doc.panels[0].width = w;
            doc.panels[0].height = h;
            let batch = clips(&game, &teams, true, None, Default::default());
            assert_eq!(batch.len(), 8);
            let one_shot = program(&doc, batch.clone());
            assert_eq!(one_shot.panels, doc.panels);
            assert_eq!(doc.scenes.len(), 1);
            assert!(doc.playlist().looped);
            assert!(
                !one_shot
                    .sequence()?
                    .items()
                    .iter()
                    .any(|clip| clip.scene_id == original)
            );
            assert!(!one_shot.sequence()?.looped());
            assert_eq!(one_shot.sequence()?.items().len(), batch.len());
            let wall = one_shot.wall()?;
            let mut numbers = vec![];
            for (scene, ms) in batch {
                let source = scene.prepare(&registry, wall.size())?;
                let frames = pixel_show::sample(&source, &wall, ms)?;
                assert_eq!(
                    frames
                        .iter()
                        .map(|(_, ticks)| u64::from(*ticks) * 10)
                        .sum::<u64>(),
                    ms
                );
                pixel_bk_light::animation::encode(&frames)?;
                let settings = &scene.layers[0].settings;
                if let Some(cards) = settings["cards"].as_array() {
                    for card in cards {
                        numbers.push(card["number"].as_str().unwrap().parse::<usize>()?);
                    }
                    assert!(frames.len() > cards.len());
                    let mut canvas = Canvas::default();
                    source.render(0, &mut canvas);
                    let first = canvas.rgb.clone();
                    source.render(ms / cards.len() as u64, &mut canvas);
                    let split = (w * (h * 7 / 16)) as usize;
                    assert_ne!(first[..split], canvas.rgb[..split]);
                    assert!(first[split..].iter().any(|pixel| *pixel != [0; 3]));
                } else {
                    assert_eq!(frames.len(), 1);
                }
            }
            assert_eq!(numbers, (1..=11).chain(1..=11).collect::<Vec<_>>());
        }
        Ok(())
    }

    #[test]
    fn lineup_preview_limits_sides_and_cannot_replay_another_match() {
        let (mut game, mut teams) = teams();
        teams[1].starters.clear();
        teams[0].formation.clear();
        assert!(clips(&game, &teams, true, Some(1), Default::default()).is_empty());
        assert!(clips(&game, &teams, false, Some(0), Default::default()).is_empty());
        let mut preview = Preview {
            game_id: game.id.clone(),
            start: Instant::now(),
            clips: clips(&game, &teams, false, None, Default::default()),
            cached: None,
        };
        assert_eq!(preview.clips.len(), 1);
        assert_eq!(preview.clips[0].0.name, "FEY 4-2-3-1");
        let mut registry = Registry::default();
        pixel_football::register(&mut registry).unwrap();
        let mut canvas = Canvas::default();
        assert!(preview.frame(&registry, &game, (64, 16), &mut canvas));
        assert!(canvas.rgb.iter().any(|p| *p != [0; 3]));
        game.id = "9".into();
        assert!(!preview.frame(&registry, &game, (64, 16), &mut canvas));
    }
}
