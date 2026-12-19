use super::{Fixture, I18n, Ui, feed};
use crate::football::{archive, art};
use pixel_football::{
    archive::Match,
    live::{Lineup, Starter},
};
use std::{thread::JoinHandle, time::Duration};

pub(super) fn published(report: &feed::Report) -> Option<(&Fixture, &[Lineup; 2])> {
    let game = report.game.as_ref()?;
    let sides = report.lineups.as_ref()?.as_ref().ok()?;
    sides
        .iter()
        .any(|s| !s.formation.is_empty() || !s.starters.is_empty())
        .then_some((game, sides))
}

pub(super) struct Sample {
    pub game: Fixture,
    pub sides: [Lineup; 2],
    label: String,
}

impl Sample {
    fn example(lang: &I18n) -> Self {
        let sample = lang.t("live-sample");
        let player = lang.t("lineup-player");
        let game = Fixture {
            id: "example".into(),
            home: format!("{sample} {}", lang.t("football-side-home")),
            away: format!("{sample} {}", lang.t("football-side-away")),
            ..Default::default()
        };
        let sides = ["4-3-3", "4-2-3-1"].map(|formation| Lineup {
            formation: formation.into(),
            starters: (1..=11)
                .map(|i| Starter {
                    id: String::new(),
                    number: i.to_string(),
                    name: format!("{player} {i}"),
                })
                .collect(),
        });
        Self {
            game,
            sides,
            label: lang.t("lineup-example"),
        }
    }

    fn saved(m: Match, lang: &I18n) -> Self {
        let game = m.game;
        let date = chrono::DateTime::from_timestamp(game.kickoff_unix, 0)
            .map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d")
                    .to_string()
            })
            .unwrap_or_default();
        let label = format!(
            "{} · {date} · {} – {}",
            lang.t("lineup-saved"),
            game.home_name,
            game.away_name
        );
        let mut sides = m.formations.map(|mut formation| {
            if formation.len() > 15 {
                formation.clear();
            }
            Lineup {
                formation,
                starters: Vec::new(),
            }
        });
        for p in m.players.into_iter().filter(|p| p.starter) {
            let starters = &mut sides[usize::from(p.away)].starters;
            if starters.len() < 11 {
                let number = if p.jersey.len() <= 3 {
                    p.jersey
                } else {
                    String::new()
                };
                starters.push(Starter {
                    id: p.id,
                    name: p.name,
                    number,
                });
            }
        }
        Self { game, sides, label }
    }
}

pub(super) struct Rehearsal {
    pub target: Option<feed::Target>,
    pub sample: Sample,
    job: Option<JoinHandle<anyhow::Result<Option<Match>>>>,
    failed: bool,
}

impl Rehearsal {
    pub fn new(target: Option<feed::Target>, lang: &I18n) -> Self {
        let job = target
            .clone()
            .map(|target| {
                std::thread::Builder::new()
                    .name("lineup-rehearsal".into())
                    .spawn(move || archive::saved_lineup(&target))
            })
            .transpose();
        Self {
            target,
            sample: Sample::example(lang),
            failed: job.is_err(),
            job: job.unwrap_or_default(),
        }
    }

    pub fn ready(&mut self, ui: &mut Ui, lang: &I18n) -> Option<&Sample> {
        if self.job.as_ref().is_some_and(|job| !job.is_finished()) {
            ui.spinner();
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            return None;
        }
        if let Some(job) = self.job.take() {
            match job.join() {
                Ok(Ok(Some(m))) => {
                    art::warm_archive(&m, ui.ctx());
                    self.sample = Sample::saved(m, lang);
                }
                Ok(Ok(None)) => {}
                _ => self.failed = true,
            }
        }
        if self.failed {
            ui.colored_label(ui.visuals().warn_fg_color, lang.t("lineup-read-error"));
        }
        ui.strong(&self.sample.label);
        Some(&self.sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        football::live::lineup::{Controls, clips},
        i18n::Language,
    };
    use pixel_football::archive::Player;

    #[test]
    fn stopping_offline_lineups_cancels_the_batch_without_publishing_a_fixture()
    -> anyhow::Result<()> {
        use crate::football::score::Scores;
        use pixel_show::playback::{Interrupt, Playback};
        use std::{sync::Arc, time::Instant};

        let mut registry = pixel_core::Registry::default();
        pixel_football::register(&mut registry)?;
        let player = Playback::new(Arc::new(registry));
        let scores = Scores::default();
        let feed = feed::Feed::new(Default::default(), &player, scores.clone())?;
        let sample = Sample::example(&I18n::new(Language::English));
        let batch = clips(&sample.game, &sample.sides, true, None, Default::default())
            .into_iter()
            .map(|(scene, duration_ms)| Interrupt {
                scene,
                duration_ms,
                slot: None,
            })
            .collect::<Vec<_>>();
        let mut doc = pixel_show::Project::default();
        doc.add_scene(batch[4].scene.clone(), 10_000);
        player.preview_at(doc, 0, 0)?;
        let status = player.status();
        assert!(!feed.play_lineup(&status, &Arc::new(sample.sides), batch.clone()));
        assert!(feed.rehearse(&status, batch.clone()));
        let wait_for = |expected: Option<&str>| {
            let start = Instant::now();
            while player.status().event.as_deref() != expected {
                assert!(
                    start.elapsed() < Duration::from_secs(3),
                    "{:?}",
                    player.status().error
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait_for(Some(&batch[0].scene.name));
        feed.cancel_alerts();
        wait_for(None);
        let report = feed.report();
        assert!(report.game.is_none() && report.lineups.is_none() && report.rows.is_empty());
        let mut options = feed::Options::default();
        options.enabled = false;
        feed.apply(&options, &scores);
        assert!(!feed.rehearse(&status, batch));
        player.stop();
        Ok(())
    }

    #[test]
    fn example_is_localized_and_has_no_real_badges_or_player_ids() -> anyhow::Result<()> {
        let mut registry = pixel_core::Registry::default();
        pixel_football::register(&mut registry)?;
        for (locale, title, player) in [
            (Language::English, "Sample", "Player"),
            (Language::Dutch, "Voorbeeld", "Speler"),
        ] {
            let lang = I18n::new(locale);
            let sample = Sample::example(&lang);
            for side in [0, 1] {
                let roster = &sample.sides[side];
                assert_eq!(roster.starters.len(), 11);
                assert_eq!(roster.starters[10].name, format!("{player} 11"));
                let batch = clips(
                    &sample.game,
                    &sample.sides,
                    true,
                    Some(side),
                    Default::default(),
                );
                assert_eq!(batch.len(), 4);
                for (scene, _) in batch {
                    let settings = &scene.layers[0].settings;
                    assert!(settings["team"].as_str().unwrap().starts_with(title));
                    assert_eq!(settings["club_id"], "");
                    for card in settings["cards"].as_array().into_iter().flatten() {
                        assert_eq!(card["player_id"], "");
                    }
                    for size in [(64, 16), (32, 32)] {
                        scene.prepare(&registry, size)?;
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn archive_rehearsal_keeps_partial_sides_without_reserves_or_example_players() {
        let lang = I18n::new(Language::English);
        let mut saved = Match::default();
        saved.formations[0] = "4-3-3".into();
        saved.players.push(Player {
            name: "Reserve".into(),
            ..Default::default()
        });
        saved.players.push(Player {
            id: "5".into(),
            name: "Lee".into(),
            jersey: "05".into(),
            away: true,
            starter: true,
            ..Default::default()
        });
        let sample = Sample::saved(saved, &lang);
        let [home, away] = sample.sides;
        assert_eq!(home.formation, "4-3-3");
        assert!(home.starters.is_empty());
        assert!(away.formation.is_empty());
        assert_eq!(
            away.starters,
            [Starter {
                id: "5".into(),
                name: "Lee".into(),
                number: "05".into()
            }]
        );
    }

    #[test]
    fn real_lineup_or_target_change_clears_the_rehearsal_and_output_choice() {
        let lang = I18n::new(Language::English);
        let mut controls = Controls::default();
        let mut options = feed::Options::default();
        let mut report = feed::Report {
            game: Some(Fixture::default()),
            ..Default::default()
        };
        for lineups in [None, Some(Err(())), Some(Ok(Default::default()))] {
            report.lineups = lineups;
            assert!(published(&report).is_none());
        }
        controls.rehearsal = Some(Rehearsal::new(None, &lang));
        controls.output = true;
        controls.needs_preview(&report, &options);
        assert!(controls.rehearsal.is_some());
        let side = Lineup {
            formation: "4-4-2".into(),
            ..Default::default()
        };
        report.lineups = Some(Ok([side, Lineup::default()].into()));
        controls.needs_preview(&report, &options);
        assert!(controls.rehearsal.is_none() && !controls.output);
        assert_eq!(published(&report).unwrap().1[0].formation, "4-4-2");
        report.lineups = None;
        controls.rehearsal = Some(Rehearsal::new(None, &lang));
        controls.output = true;
        options.target = Some(feed::Target::main_club());
        controls.needs_preview(&report, &options);
        assert!(controls.rehearsal.is_none() && !controls.output);
        assert!(report.lineups.is_none());
    }
}
