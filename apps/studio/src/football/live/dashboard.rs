use super::{Editor, Fixture, I18n, Options, Ui, feed::Report, lineup};
use crate::{
    football::{Page, prematch},
    theme,
};
use chrono::{DateTime, Local, Utc};
use eframe::egui;
use pixel_football::live::{Lineup, Starter, Summary};
use pixel_show::playback::Snapshot;
use std::collections::HashSet;

fn readiness(
    options: &Options,
    s: &Snapshot,
    allowed: bool,
    busy: bool,
    live: bool,
) -> &'static str {
    if !allowed {
        "history-filtered"
    } else if options.target.is_none() {
        "lineup-follow"
    } else if !(options.kickoff
        || options.goals
        || options.half
        || options.end
        || !options.commentary.enabled.is_empty())
    {
        "history-disabled"
    } else if s.blanked {
        "tray-blanked"
    } else if s.paused {
        "tray-paused"
    } else if busy || s.uploading {
        "tray-busy"
    } else if !s.playing {
        "live-start-output"
    } else if !live {
        "preview"
    } else {
        "live"
    }
}

fn fixtures(report: &Report, now: i64) -> Vec<&Fixture> {
    let mut seen = HashSet::new();
    if let Some(game) = &report.game {
        seen.insert(&game.id);
    }
    let mut games = prematch::upcoming(&report.rows, now)
        .filter(|f| !f.id.is_empty() && DateTime::from_timestamp(f.kickoff_unix, 0).is_some())
        .collect::<Vec<_>>();
    games.sort_by_key(|f| f.kickoff_unix);
    games.retain(|f| seen.insert(&f.id));
    games
}

fn kickoff(game: &Fixture) -> String {
    DateTime::from_timestamp(game.kickoff_unix, 0)
        .filter(|_| game.kickoff_unix > 0)
        .map(|at| at.with_timezone(&Local).format("%d-%m  %H:%M").to_string())
        .unwrap_or_else(|| game.kickoff.clone())
}

fn upcoming(ui: &mut Ui, lang: &I18n, report: &Report) {
    let games = fixtures(report, Utc::now().timestamp());
    if games.is_empty() {
        if report.rows.iter().any(|r| r.checked.is_some())
            && report
                .rows
                .iter()
                .all(|r| r.failed.is_empty() && !r.next_failed)
            && report.game.as_ref().is_none_or(|g| g.live || g.finished)
        {
            ui.weak(lang.t("matchday-empty"));
        }
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.strong(lang.t("matchday-upcoming"));
        ui.weak(lang.t("schedule-local"));
    });
    let height = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
    egui::ScrollArea::vertical()
        .id_salt("upcoming-fixtures")
        .max_height(3. * height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for game in games {
                let kickoff = kickoff(game);
                let label = format!("{kickoff}    {} – {}", game.home, game.away);
                ui.add(egui::Label::new(label).truncate())
                    .on_hover_text(format!(
                        "{kickoff}    {} – {}    {}",
                        game.home_name, game.away_name, game.league
                    ));
            }
        });
}

fn score(ui: &mut Ui, lang: &I18n, report: &Report) {
    ui.horizontal_wrapped(|ui| {
        ui.strong(lang.t("dashboard-title"));
        if let Some(game) = &report.game {
            let (score, phase) = if game.live || game.finished {
                let phase = if game.finished {
                    lang.t("live-final")
                } else if game.clock.is_empty() {
                    lang.t("match-no-clock")
                } else {
                    game.clock.clone()
                };
                (format!("{}–{}", game.home_score, game.away_score), phase)
            } else {
                ("–".into(), kickoff(game))
            };
            let title = format!("{}  {score}  {}", game.home, game.away);
            ui.label(
                egui::RichText::new(title)
                    .heading()
                    .strong()
                    .color(theme::accent(ui)),
            )
            .on_hover_text(format!("{} – {}", game.home_name, game.away_name));
            ui.label(phase);
        } else {
            ui.weak(
                lang.t(if report.rows.iter().any(|row| row.checked.is_some()) {
                    "live-no-game"
                } else {
                    "match-waiting"
                }),
            );
        }
    });
}

fn provider(ui: &mut Ui, lang: &I18n, report: &Report) {
    ui.horizontal_wrapped(|ui| {
        ui.strong("ESPN");
        if report
            .rows
            .iter()
            .any(|r| !r.failed.is_empty() || r.next_failed)
        {
            ui.colored_label(ui.visuals().warn_fg_color, lang.t("live-failed"));
        }
        let last = report
            .rows
            .iter()
            .filter_map(|row| {
                let current = row
                    .game
                    .as_ref()
                    .zip(report.game.as_ref())
                    .is_some_and(|(a, b)| a.id == b.id);
                Some((current, row.checked?))
            })
            .max();
        if let Some((_, last)) = last {
            ui.weak(format!(
                "{}  {} s",
                lang.t("live-age"),
                last.elapsed().as_secs()
            ));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
        }
    });
    if report.details_failed {
        ui.colored_label(ui.visuals().warn_fg_color, lang.t("live-history-error"));
    }
}

fn starters<'a>(
    ui: &mut Ui,
    lang: &I18n,
    game: &Fixture,
    sides: &'a [Lineup; 2],
) -> Option<(&'a Starter, bool)> {
    let mut selected = None;
    let height = ui.spacing().interact_size.y;
    let hint = lang.t("matchday-player");
    ui.strong(lang.t("lineup-starters"));
    ui.columns(2, |cols| {
        for (i, team) in [&game.home, &game.away].into_iter().enumerate() {
            let side = &sides[i];
            let title = format!("{team}  {}  ({})", side.formation, side.starters.len());
            cols[i]
                .add(egui::Label::new(egui::RichText::new(&title).strong()).truncate())
                .on_hover_text(title);
        }
    });
    egui::ScrollArea::vertical()
        .id_salt(("match-starters", &game.id))
        .max_height(4. * (height + ui.spacing().item_spacing.y))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.columns(2, |cols| {
                for (i, side) in sides.iter().enumerate() {
                    for player in &side.starters {
                        let name = if player.number.is_empty() {
                            player.name.clone()
                        } else {
                            format!("#{} {}", player.number, player.name)
                        };
                        let button = egui::Button::new((name.as_str(), egui::Atom::grow()))
                            .min_size(egui::vec2(cols[i].available_width(), height))
                            .truncate();
                        if cols[i]
                            .push_id((&player.id, &player.name, &player.number), |ui| {
                                ui.add(button)
                            })
                            .inner
                            .on_hover_text(format!("{name} · {hint}"))
                            .clicked()
                        {
                            selected = Some((player, i == 1));
                        }
                    }
                }
            });
        });
    selected
}

fn summary(report: &Report) -> Option<&Summary> {
    let game = report.game.as_ref()?;
    report.summary.as_deref().filter(|s| {
        s.game.id == game.id && s.game.home_id == game.home_id && s.game.away_id == game.away_id
    })
}

fn details<'a>(
    ui: &mut Ui,
    lang: &I18n,
    game: &Fixture,
    report: &'a Report,
    controls: &mut lineup::Controls,
    options: &Options,
) -> Option<(&'a Starter, bool)> {
    let summary = summary(report);
    let sides = report
        .lineups
        .as_ref()
        .and_then(|s| s.as_deref().ok())
        .or_else(|| summary.map(|s| &s.lineups));
    let roster = |ui: &mut Ui| {
        if let Some(sides) = sides.filter(|sides| {
            sides
                .iter()
                .any(|s| !s.starters.is_empty() || !s.formation.is_empty())
        }) {
            starters(ui, lang, game, sides)
        } else {
            ui.strong(lang.t("lineup-starters"));
            ui.weak(lang.t(
                if report.details_failed || matches!(report.lineups, Some(Err(_))) {
                    "lineup-failed"
                } else if sides.is_none() {
                    "lineup-loading"
                } else {
                    "lineup-unavailable"
                },
            ));
            None
        }
    };
    let mut plays = |ui: &mut Ui| {
        if let Some(summary) = summary {
            if !summary.events.is_empty() {
                controls.recent(ui, lang, game, summary, options);
            } else if game.live || game.finished {
                ui.weak(lang.t("matchday-no-events"));
            }
        }
        upcoming(ui, lang, report);
    };
    if ui.available_width() >= 640. {
        ui.columns(2, |cols| {
            let selected = roster(&mut cols[0]);
            plays(&mut cols[1]);
            selected
        })
    } else {
        let selected = roster(ui);
        plays(ui);
        selected
    }
}

impl Editor {
    pub(super) fn match_dashboard(&mut self, ui: &mut Ui, report: &Report) {
        let status = readiness(
            &self.live_match.options,
            &self.snapshot,
            self.alert_sources().football,
            self.busy(),
            self.devices.live,
        );
        let lang = &self.lang;
        let mut history = false;
        let live = &mut self.live_match;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            score(ui, lang, report);
            provider(ui, lang, report);
            ui.horizontal_wrapped(|ui| {
                for page in [Page::Players, Page::Scoreboard, Page::Archive] {
                    if ui.link(lang.t(page.title())).clicked() {
                        if page == Page::Players {
                            live.players.select_match(false);
                        }
                        live.page = page;
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui.link(lang.t("live-events")).clicked() {
                    live.page = Page::Alerts;
                }
                if status == "live" {
                    ui.colored_label(theme::accent(ui), lang.t(status));
                } else {
                    ui.label(lang.t(status));
                }
                history = ui.small_button(lang.t("history-title")).clicked();
            });
            if let Some(game) = &report.game {
                if let Some((starter, away)) =
                    details(ui, lang, game, report, &mut live.lineup, &live.options)
                {
                    live.players.open_starter(game, starter, away);
                    live.page = Page::Players;
                }
            } else {
                upcoming(ui, lang, report);
            }
        });
        if history {
            self.open_history();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{football::feed::Row, i18n::Language, test_ui::visible};
    use egui::{Context, Pos2, RawInput, Rect};
    use pixel_football::archive;

    fn game(id: &str, when: i64) -> Fixture {
        Fixture {
            id: id.into(),
            home: "AZ".into(),
            away: "FEY".into(),
            kickoff_unix: when,
            status: "STATUS_SCHEDULED".into(),
            ..Default::default()
        }
    }

    #[test]
    fn fixtures_filter_shared_games_stale_calendar_entries_and_invalid_times() {
        let current = game("main", 800);
        let mut started = game("started", 950);
        started.live = true;
        let mut cancelled = game("cancelled", 700);
        cancelled.status = "STATUS_CANCELED".into();
        let mut report = Report {
            game: Some(current.clone()),
            ..Default::default()
        };
        for (now, next) in [
            (current, game("second", 900)),
            (game("first", 600), game("second", 900)),
            (started, game("started", 950)),
            (cancelled, game("bad", i64::MAX)),
            (game("past", 200), game("first", 600)),
        ] {
            report.rows.push(Row {
                game: Some(now),
                next: Some(next),
                ..Default::default()
            });
        }
        let ids = fixtures(&report, 200)
            .into_iter()
            .map(|f| f.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["first", "second"]);
    }

    #[test]
    fn dashboard_keeps_both_teams_score_recent_play_and_fixture_in_narrow_and_wide_docks() {
        let lang = I18n::new(Language::English);
        let mut current = game("match", 0);
        current.live = true;
        current.home_score = 2;
        current.away_score = 1;
        current.clock = "43'".into();
        let mut next = game("next", Utc::now().timestamp() + 7200);
        next.home = "PSV".into();
        let mut report = Report {
            game: Some(current.clone()),
            rows: vec![Row {
                next: Some(next),
                ..Default::default()
            }],
            summary: Some(
                Summary {
                    game: current.clone(),
                    lineups: ["Ravi", "Lee"].map(|name| Lineup {
                        formation: "4-3-3".into(),
                        starters: vec![Starter {
                            id: name.into(),
                            number: "9".into(),
                            name: name.into(),
                        }],
                    }),
                    events: vec![archive::Event {
                        kind: archive::Kind::Goal,
                        clock: "38'".into(),
                        player: "Ravi".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }
                .into(),
            ),
            ..Default::default()
        };
        for width in [280., 900.] {
            let ctx = Context::default();
            let mut controls = lineup::Controls::default();
            let mut selected = None;
            let mut draw = |events| {
                ctx.run_ui(
                    RawInput {
                        events,
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 600.))),
                        ..Default::default()
                    },
                    |ui| {
                        score(ui, &lang, &report);
                        selected = details(
                            ui,
                            &lang,
                            &current,
                            &report,
                            &mut controls,
                            &Options::default(),
                        );
                    },
                )
            };
            let frame = draw(vec![]);
            for label in ["2–1", "43'", "38'", "#9 Ravi", "PSV", "Upcoming fixtures"] {
                assert!(
                    visible(&frame, label).is_some(),
                    "{label} missing at {width}"
                );
            }
            let pos = visible(&frame, "#9 Lee").unwrap();
            for events in crate::test_ui::primary_click(pos) {
                draw(events);
            }
            let (player, away) = selected.unwrap();
            assert!(away);
            assert_eq!(player.name, "Lee");
        }
        report.game.as_mut().unwrap().away_id = "changed".into();
        assert!(summary(&report).is_none());
    }

    #[test]
    fn preview_and_blocked_routes_are_not_reported_on_air() {
        let mut options = Options::default();
        options.follow(super::super::Target::main_club());
        options.goals = true;
        let mut s = Snapshot {
            playing: true,
            ..Default::default()
        };
        assert_eq!(readiness(&options, &s, true, false, true), "live");
        assert_eq!(readiness(&options, &s, true, false, false), "preview");
        assert_eq!(
            readiness(&options, &s, false, false, true),
            "history-filtered"
        );
        s.blanked = true;
        assert_eq!(readiness(&options, &s, true, false, true), "tray-blanked");
    }
}
