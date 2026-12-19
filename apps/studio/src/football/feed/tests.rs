use super::visuals::{Step, Visual, Visuals};
use super::*;
use crate::football::score::Scores;
use pixel_core::{Canvas, Registry};
use pixel_show::playback::Playback;

fn fixture() -> Fixture {
    Fixture {
        id: "1".into(),
        home: "AZ".into(),
        away: "FEY".into(),
        home_id: "2".into(),
        away_id: "142".into(),
        live: true,
        ..Default::default()
    }
}

#[test]
fn goal_uses_one_reserved_intro_then_the_actual_score() {
    let mut game = fixture();
    let options = Options {
        target: Some(Target::main_club()),
        club_only: true,
        ..Default::default()
    };
    assert!(options.target.as_ref().unwrap().accepts(&game));
    let mut tracker = Tracker::default();
    assert!(tracker.observe(&game).is_empty());
    game.away_score = 1;
    let batch = alerts(&options, &game, &tracker.observe(&game), Some(10));
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0].slot, Some(10));
    assert_eq!(batch[1].slot, None);
    assert_eq!(batch[1].scene.name, "AZ 0-1 FEY");
    assert!(tracker.observe(&game).is_empty());
    game.home_score = 1;
    let batch = alerts(&options, &game, &tracker.observe(&game), Some(10));
    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].scene.name, "AZ 1-1 FEY");
}

#[test]
fn live_penalty_and_manual_replay_keep_the_custom_intro_and_scorer() -> anyhow::Result<()> {
    let mut state = State::default();
    state.options.commentary.presentation = ron::from_str("(mode:Ticker)")?;
    state.options.commentary.symbols = serde_json::from_value(json!({
        "goal": {"template": "{speler} {score}"}
    }))?;
    let game = Fixture {
        home_score: 1,
        clock: "24'".into(),
        ..fixture()
    };
    let notice = live::Notice {
        game: game.clone(),
        event: MatchEvent::Goal { home: true },
        detail: Some(pixel_football::archive::Event {
            kind: pixel_football::archive::Kind::Penalty,
            player: "Sky".into(),
            score: Some([1, 0]),
            ..Default::default()
        }),
        suppressed: false,
    };
    state.options.visuals.intro_options.duration_ms = 450;
    state.options.visuals.intro_options.fit = "cover".into();
    state.options.visuals.intro = Visual::Image("intro.gif".into());
    let mut batches = state.batches(&[notice], Some(10), &Scores::default());
    assert_eq!(batches.len(), 1);
    let (batch, _, _) = batches.pop().unwrap();
    for cues in [batch, state.repeat_goal(&game, Some(10))] {
        assert_eq!(cues.len(), 3);
        assert_eq!(cues[0].duration_ms, 450);
        assert!(cues[0].slot.is_none());
        assert_eq!(cues[0].scene.layers[0].settings["fit"], "cover");
        assert_eq!(cues[0].scene.layers[0].settings["repeat"], false);
        assert_eq!(cues[1].scene.layers[0].settings["ticker"], "Sky 1-0");
        assert_eq!(cues[2].scene.layers[0].settings["home_score"], 1);
    }
    state.options.visuals.intro = Visual::Snapshot(board(&game));
    let cues = state.repeat_goal(&game, Some(10));
    assert_eq!(cues[0].duration_ms, 450);
    assert_eq!(cues[0].scene, board(&game));
    Ok(())
}

#[test]
fn stale_matches_rebaseline_and_disabled_alerts_stay_silent() {
    let mut game = fixture();
    let mut tracker = Tracker::default();
    let mut last = None;
    let now = Instant::now();
    assert!(changes(&mut tracker, &mut last, now, &game).is_empty());
    game.away_score = 2;
    let later = now + Duration::from_secs(300);
    assert!(changes(&mut tracker, &mut last, later, &game).is_empty());
    game.away_score = 3;
    let update = changes(
        &mut tracker,
        &mut last,
        later + Duration::from_secs(16),
        &game,
    );
    assert_eq!(update, [MatchEvent::Goal { home: false }]);
    let off = Options {
        goals: false,
        ..Default::default()
    };
    assert!(alerts(&off, &game, &update, None).is_empty());
    assert_eq!(alerts(&off, &game, &[MatchEvent::HalfTime], None).len(), 1);
}

#[test]
fn closing_the_player_does_not_depend_on_the_polling_thread() {
    let player = Playback::new(Arc::new(pixel_core::Registry::default()));
    let sender = player.interrupts();
    drop(player);
    assert!(sender.status().is_none());
    assert!(!sender.interrupt_many_for(0, vec![intro(None)]));
}

fn preview_base(player: &Playback) -> anyhow::Result<()> {
    let mut doc = pixel_show::Project::default();
    doc.add_scene(
        Scene {
            name: "Base".into(),
            layers: vec![Layer::new("solid", json!({"color": [12, 34, 56]}))],
        },
        10_000,
    );
    player.preview_at(doc, 0, 0)?;
    Ok(())
}

#[test]
fn deck_uses_real_scores_and_only_replays_an_observed_goal() -> anyhow::Result<()> {
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    pixel_football::register(&mut registry)?;
    let player = Playback::new(Arc::new(registry));
    let feed = Feed::new(egui::Context::default(), &player, Scores::default())?;
    preview_base(&player)?;
    let status = player.status();
    assert!(!feed.deck_alert(&status, false));
    let mut game = fixture();
    game.away_score = 3;
    feed.state.lock().unwrap().report.game = Some(game.clone());
    assert!(!feed.deck_alert(&status, true));
    assert!(feed.deck_alert(&status, false));
    let wait = |expected: &str| {
        let start = Instant::now();
        while player.status().event.as_deref() != Some(expected) {
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "{:?}",
                player.status().error
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait("AZ 0-3 FEY");
    feed.state.lock().unwrap().report.last_goal = Some(game.clone());
    assert!(feed.deck_alert(&status, true));
    game.away_score = 2;
    feed.state.lock().unwrap().correct_replay(&game);
    assert_eq!(player.status().event.as_deref(), Some("AZ 0-3 FEY"));
    feed.player.cancel_own();
    let start = Instant::now();
    while player.status().event.is_some() {
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "queued celebration survived a reversal"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    feed.state.lock().unwrap().report.last_goal = Some(game);
    assert!(feed.deck_alert(&status, true));
    wait("GOAL!");
    wait("AZ 0-2 FEY");
    player.stop();
    assert!(!feed.deck_alert(&status, true));
    Ok(())
}

#[test]
fn lineup_rejects_stale_data_and_the_whole_starting_eleven_fits_the_queue() -> anyhow::Result<()> {
    let mut registry = Registry::default();
    pixel_football::register(&mut registry)?;
    let player = Playback::new(Arc::new(registry));
    let feed = Feed::new(egui::Context::default(), &player, Scores::default())?;
    let game = fixture();
    let team = live::Lineup {
        formation: "4-3-3".into(),
        starters: (1..=11)
            .map(|i| live::Starter {
                id: i.to_string(),
                name: format!("Starter {i}"),
                number: i.to_string(),
            })
            .collect(),
    };
    let sides = Arc::new([team.clone(), team]);
    let mut doc = pixel_show::Project::default();
    doc.add_scene(board(&game), 10_000);
    player.preview_at(doc, 0, 0)?;
    let batch = pixel_football::lineup::clips(&game, &sides, true, None)
        .into_iter()
        .map(|(scene, duration_ms)| Interrupt {
            scene,
            duration_ms,
            slot: None,
        })
        .collect::<Vec<_>>();
    assert!(!feed.play_lineup(&player.status(), &sides, batch.clone()));
    feed.state.lock().unwrap().report.lineups = Some(Ok(sides.clone()));
    assert!(feed.play_lineup(&player.status(), &sides, batch));
    let start = Instant::now();
    while player.status().event.as_deref() != Some("AZ 4-3-3") {
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "{:?}",
            player.status().error
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    feed.player.cancel_own();
    while player.status().event.is_some() {
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(5));
    }
    player.stop();
    Ok(())
}

#[test]
fn muting_drops_pending_alerts_but_preserves_the_manual_goal_and_feed_history() -> anyhow::Result<()>
{
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    pixel_football::register(&mut registry)?;
    let player = Playback::new(Arc::new(registry));
    let feed = Feed::new(egui::Context::default(), &player, Scores::default())?;
    let game = fixture();
    let mut doc = pixel_show::Project::default();
    doc.add_scene(board(&game), 10_000);
    player.preview_at(doc, 0, 0)?;
    let status = player.status();
    let goals = [MatchEvent::Goal { home: true }];
    let automatic = || feed.state.lock().unwrap().incoming(&game, &goals, None);
    feed.automatic.hold_pending(true);
    let mut pending = automatic();
    pending[0].scene.name = "Automatic".into();
    pending[0].duration_ms = 10_000;
    assert!(
        feed.automatic
            .enqueue(status.playback_id, pending, 20, Duration::from_secs(30))
    );
    feed.allow_alerts(false);
    assert!(automatic().is_empty());
    assert_eq!(feed.report().last_goal.as_ref(), Some(&game));
    feed.automatic.hold_pending(false);
    assert!(feed.deck_alert(&status, true));
    let start = Instant::now();
    while player.status().event.as_deref() != Some("GOAL!") {
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(5));
    }
    feed.allow_alerts(true);
    assert!(!automatic().is_empty());
    player.stop();
    Ok(())
}

#[test]
fn changing_visuals_cancels_the_active_test_and_its_queued_score() -> anyhow::Result<()> {
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    pixel_football::register(&mut registry)?;
    let scores = Scores::default();
    scores.register(&mut registry)?;
    let player = Playback::new(Arc::new(registry));
    let feed = Feed::new(egui::Context::default(), &player, scores.clone())?;
    preview_base(&player)?;
    let status = player.status();
    let wait = |expected: Option<&str>| {
        let start = Instant::now();
        loop {
            let current = player.status();
            if current.event.as_deref() == expected
                && (expected.is_some() || current.frame[0] == [12, 34, 56])
            {
                return current;
            }
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "{:?}",
                current.error
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    assert!(feed.play_test(&status, Step::Intro, "Sample"));
    wait(Some("Sample - GOAL!"));
    let mut options = Options::default();
    options.commentary.expiry_seconds = 0;
    options.commentary.symbols = serde_json::from_value(json!({
        "goal": {"template": "Goal {home}", "banner_color": [124, 240, 240]}
    }))?;
    feed.apply(&options, &scores);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(player.status().event.as_deref(), Some("Sample - GOAL!"));
    options.visuals.intro = Visual::Panel;
    feed.apply(&options, &scores);
    let resumed = wait(None);
    assert_eq!(resumed.playback_id, status.playback_id);
    assert_eq!(resumed.frame[0], [12, 34, 56]);
    Ok(())
}

#[test]
fn legacy_options_keep_studio_defaults_and_the_five_visuals_persist_independently() {
    let mut options: Options = ron::from_str("(half:false,club_only:true)").unwrap();
    assert!(options.club_only && !options.half && options.goals);
    assert_eq!(options.secondary, plan::Secondary::Full);
    assert!(!options.archive_finals);
    assert!(!options.archive_live);
    assert_eq!(options.visuals, Visuals::default());
    assert!(!options.reserve_intro());
    options.target = Some(Target::main_club());
    assert!(options.reserve_intro());
    options.visuals = Visuals {
        palette: None,
        intro: Visual::Panel,
        score: Visual::Studio,
        kickoff: Visual::Image("intro.gif".into()),
        half: Visual::Panel,
        end: Visual::Image("eindstand.png".into()),
        ..Default::default()
    };
    assert!(!options.reserve_intro());
    let saved = ron::to_string(&options).unwrap();
    assert_eq!(ron::from_str::<Options>(&saved).unwrap(), options);
    options.visuals.intro = Visual::Image("intro.gif".into());
    assert!(!options.reserve_intro());
    options.visuals.intro = Visual::Studio;
    assert!(options.reserve_intro());
    options.goals = false;
    assert!(!options.reserve_intro());
    options.goals = true;
    options.enabled = false;
    assert!(!options.reserve_intro());
}

#[test]
fn archive_queue_is_opt_in_and_independent_of_muted_alerts() -> anyhow::Result<()> {
    let player = Playback::new(Arc::new(Registry::default()));
    let feed = Feed::new(egui::Context::default(), &player, Scores::default())?;
    let mut f = Fixture {
        live: false,
        finished: true,
        ..fixture()
    };
    let end = [MatchEvent::Final];
    feed.allow_alerts(false);
    {
        let mut state = feed.state.lock().unwrap();
        assert!(state.incoming(&f, &end, None).is_empty());
        assert!(state.finals.is_empty());
        state.options.archive_finals = true;
        state.options.end = false;
        assert!(state.incoming(&f, &[MatchEvent::HalfTime], None).is_empty());
        assert!(state.finals.is_empty());
        assert!(state.incoming(&f, &end, None).is_empty());
        f.id = "2".into();
        state.incoming(&f, &end, None);
    }
    let finals = feed.take_finals();
    assert_eq!(
        finals.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
        ["1", "2"]
    );
    assert!(feed.take_finals().is_empty());
    feed.state.lock().unwrap().incoming(&f, &end, None);
    feed.apply(&Options::default(), &Scores::default());
    assert!(feed.take_finals().is_empty());
    Ok(())
}

#[test]
fn native_goal_and_test_share_visuals_without_recalling_a_stale_intro() -> anyhow::Result<()> {
    let options = Options {
        target: Some(Target::main_club()),
        club_only: true,
        visuals: Visuals {
            intro: Visual::Panel,
            score: Visual::Panel,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut f = Fixture {
        home_score: 9,
        away_score: 99,
        ..fixture()
    };
    let goal = MatchEvent::Goal { home: false };
    let batch = alerts(&options, &f, &[goal], Some(10));
    let test = options
        .visuals
        .test(Step::Intro, Some(&f), Some(10), "Sample");
    assert_eq!(batch.len(), 2);
    assert_eq!(test.len(), 2);
    for (live, trial) in batch.iter().zip(test) {
        assert_eq!(live.scene, trial.scene);
        assert_eq!(live.duration_ms, trial.duration_ms);
        assert!(live.slot.is_none() && trial.slot.is_none());
    }
    let text = &batch[0].scene.layers[0];
    assert_eq!(text.kind, pixel_sources::PANEL_TEXT);
    assert_eq!(text.settings["text"], "GOAL!");
    let score = &batch[1].scene.layers[0];
    assert_eq!(score.kind, "panel-score");
    assert_eq!(score.settings, json!({"home": 9, "away": 99}));
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    for size in [(64, 16), (32, 32)] {
        assert!(
            batch[0]
                .scene
                .prepare(&registry, size)?
                .native_text()
                .is_some()
        );
        let board = batch[1].scene.prepare(&registry, size)?;
        assert_eq!(
            board.panel_program(),
            Some(pixel_core::PanelProgram::Score { home: 9, away: 99 })
        );
        let text = board
            .native_text()
            .expect("score must support fixed panel text");
        assert_eq!(text.effect, pixel_core::TextEffect::Fixed);
    }
    let other = alerts(&options, &f, &[MatchEvent::Goal { home: true }], Some(10));
    assert_eq!(other.len(), 1);
    assert_eq!(other[0].scene, batch[1].scene);
    f.away_score = 100;
    let overflow = alerts(&options, &f, &[goal], None);
    assert_eq!(overflow[1].scene, board(&f));
    let sample = options
        .visuals
        .test(Step::Intro, None, Some(10), "Voorbeeld");
    assert!(sample.iter().all(|e| e.scene.name.starts_with("Voorbeeld")));
    assert_eq!(
        sample[1].scene.layers[0].settings,
        json!({"home": 1, "away": 0})
    );
    Ok(())
}

#[test]
fn phase_options_keep_enabled_announcements_and_merge_duplicate_studio_scores() -> anyhow::Result<()>
{
    let f = fixture();
    let goal = MatchEvent::Goal { home: true };
    let mut options = Options::default();
    let finish = [goal, MatchEvent::Final];
    let default = alerts(&options, &f, &finish, Some(10));
    assert_eq!(default.len(), 2);
    assert_eq!(default[0].scene, intro(None).scene);
    assert_eq!(default[1].scene, board(&f));
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    options.visuals.kickoff = Visual::Panel;
    options.visuals.half = Visual::Panel;
    options.visuals.end = Visual::Panel;
    for (event, step, text) in [
        (MatchEvent::Kickoff, Step::Kickoff, "KICK-OFF"),
        (MatchEvent::HalfTime, Step::Half, "HT"),
        (MatchEvent::Final, Step::End, "FT"),
    ] {
        let batch = alerts(&options, &f, &[event], Some(10));
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].slot, None);
        let scene = &batch[0].scene;
        assert_eq!(scene.layers[0].settings["text"], text);
        assert_eq!(
            scene,
            &options.visuals.test(step, Some(&f), Some(10), "Sample")[0].scene
        );
        for size in [(64, 16), (32, 32)] {
            assert!(scene.prepare(&registry, size)?.native_text().is_some());
        }
    }
    let batch = alerts(&options, &f, &finish, Some(10));
    assert_eq!(batch.len(), 3);
    assert_eq!(batch[0].slot, Some(10));
    assert_eq!(batch[1].scene, board(&f));
    assert_eq!(batch[2].scene.layers[0].settings["text"], "FT");
    let early = alerts(&options, &f, &[MatchEvent::Kickoff, goal], Some(10));
    assert_eq!(early[0].scene.layers[0].settings["text"], "KICK-OFF");
    assert_eq!(early[1].slot, Some(10));
    assert_eq!(early[2].scene, board(&f));
    options.kickoff = false;
    options.half = false;
    options.end = false;
    let phases = [MatchEvent::Kickoff, MatchEvent::HalfTime, MatchEvent::Final];
    assert!(alerts(&options, &f, &phases, Some(10)).is_empty());
    Ok(())
}

#[test]
fn copied_scene_preserves_layer_settings_and_skips_the_reserved_slot() -> anyhow::Result<()> {
    let mut scene = intro(None).scene;
    scene.layers.push(Layer::new(
        "text",
        json!({"text": "FEY", "color": [255, 0, 0]}),
    ));
    let visuals = Visuals {
        intro: Visual::Snapshot(scene.clone()),
        ..Default::default()
    };
    let saved = ron::to_string(&visuals)?;
    let loaded: Visuals = ron::from_str(&saved)?;
    assert_eq!(loaded, visuals);
    let alert = loaded.event(Step::Intro, &fixture(), Some(10));
    assert!(alert.slot.is_none());
    assert_eq!(alert.scene, scene);
    Ok(())
}

#[test]
fn linked_images_load_at_playback_and_fall_back_after_corruption_or_deletion() -> anyhow::Result<()>
{
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    pixel_football::register(&mut registry)?;
    let scores = Scores::default();
    scores.register(&mut registry)?;
    let dir = std::env::temp_dir().join(format!("football-alert-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let file = dir.join("goal.png");
    let choice = Visual::Image(file.to_str().unwrap().into());
    let visuals = Visuals {
        intro: choice.clone(),
        score: choice,
        ..Default::default()
    };
    let f = fixture();
    let alerts = visuals.test(Step::Intro, Some(&f), Some(10), "Sample");
    assert!(alerts.iter().all(|e| e.slot.is_none()));
    let paint = |scene: &Scene| -> anyhow::Result<_> {
        let mut canvas = Canvas::default();
        scene.prepare(&registry, (64, 16))?.render(0, &mut canvas);
        Ok(canvas.rgb)
    };
    let originals = [intro(None).scene, board(&f)];
    for (event, original) in alerts.iter().zip(&originals) {
        assert!(registry.get(&event.scene.layers[0].kind).is_none());
        assert_eq!(paint(&event.scene)?, paint(original)?);
    }
    assert!(scores.media.failed(file.to_str().unwrap()));
    let other = dir.join("second.gif");
    let mut broken = alerts[0].scene.clone();
    broken.layers[0].settings["path"] = json!(other);
    assert_eq!(paint(&broken)?, paint(&originals[0])?);
    assert!(scores.media.failed(file.to_str().unwrap()));
    image::RgbImage::from_pixel(64, 16, image::Rgb([43, 110, 228])).save(&file)?;
    for event in &alerts {
        assert_eq!(paint(&event.scene)?, vec![[43, 110, 228]; 1024]);
    }
    assert!(!scores.media.failed(file.to_str().unwrap()));
    assert!(scores.media.failed(other.to_str().unwrap()));
    std::fs::copy("../../projects/north-pole/01 Winter Village.gif", &file)?;
    assert!(alerts[1].scene.prepare(&registry, (32, 32))?.animated());
    std::fs::write(&file, b"broken image")?;
    for (event, original) in alerts.iter().zip(&originals) {
        assert_eq!(paint(&event.scene)?, paint(original)?);
    }
    std::fs::remove_file(file)?;
    assert_eq!(paint(&alerts[0].scene)?, paint(&originals[0])?);
    std::fs::remove_dir(dir)?;
    Ok(())
}
