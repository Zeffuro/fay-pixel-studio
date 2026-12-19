use super::*;

#[test]
fn match_restores_the_playlist_position_at_half_and_after_final_dispatch() -> anyhow::Result<()> {
    let player = output_at(60_000, 7500)?;
    let options = MatchSchedule {
        prematch_lead_seconds: 3615,
        preboard_lead_seconds: 29,
        ..settings()
    };
    let mut state = Automatic::default();
    let mut game = fixture();
    let now = Instant::now();
    let base = wait(&player, None);
    let tick = |state: &mut Automatic, game: &Fixture, seconds: i64, pending| {
        let mut report = report(game);
        if pending {
            report.pending_finals.push(game.clone());
        }
        state.tick(
            &player,
            &player.status(),
            &options,
            &report,
            now + Duration::from_secs((3616 + seconds) as u64),
            START + seconds,
        );
    };
    tick(&mut state, &game, -3616, false);
    assert!(state.handle.is_none());
    tick(&mut state, &game, -3615, false);
    let countdown = wait(&player, Some("01:00:15"));
    assert!(countdown.elapsed_ms >= 7500);
    tick(&mut state, &game, -30, false);
    wait(&player, Some("00:30"));
    tick(&mut state, &game, -29, false);
    let pre = wait(&player, Some("AZ 0-0 FEY"));
    game.live = true;
    game.clock = "1'".into();
    tick(&mut state, &game, 0, false);
    assert_eq!(
        state.handle.as_ref().unwrap().1.layers[0].settings["clock"],
        "1'"
    );
    assert_eq!(pre.elapsed_ms, countdown.elapsed_ms);
    game.clock = "HT".into();
    tick(&mut state, &game, 46 * 60, false);
    let half = wait(&player, None);
    assert_eq!(half.playback_id, base.playback_id);
    assert_eq!(half.frame, base.frame);
    assert!(half.elapsed_ms >= pre.elapsed_ms);
    game.clock = "46'".into();
    tick(&mut state, &game, 58 * 60, false);
    let second = wait(&player, Some("AZ 0-0 FEY"));
    game.live = false;
    game.finished = true;
    game.clock = "FT".into();
    game.away_score = 1;
    tick(&mut state, &game, 105 * 60, true);
    let final_board = wait(&player, Some("AZ 0-1 FEY"));
    assert_ne!(second.frame, final_board.frame);
    assert_eq!(second.elapsed_ms, final_board.elapsed_ms);
    assert!(player.interrupt(Interrupt {
        scene: text("Final".into(), false),
        duration_ms: 200,
        slot: None
    }));
    wait(&player, Some("Final"));
    tick(&mut state, &game, 105 * 60, false);
    let restored = wait(&player, None);
    assert_eq!(restored.playback_id, base.playback_id);
    assert_eq!(restored.frame, base.frame);
    assert!(restored.elapsed_ms >= second.elapsed_ms);
    let zero = MatchSchedule {
        prematch_lead_seconds: 0,
        preboard_lead_seconds: 0,
        ..settings()
    };
    state.tick(
        &player,
        &restored,
        &zero,
        &report(&fixture()),
        now,
        START - 1,
    );
    assert!(state.handle.is_none());
    state.tick(&player, &restored, &zero, &report(&fixture()), now, START);
    wait(&player, Some("AZ 0-0 FEY"));
    player.stop();
    Ok(())
}

#[test]
fn pending_final_never_acquires_output_and_expires_without_confirmation() -> anyhow::Result<()> {
    let player = output(60_000)?;
    let mut state = Automatic::default();
    let now = Instant::now();
    let live = report(&Fixture {
        live: true,
        ..fixture()
    });
    let pending = feed::Report {
        pending_finals: vec![Fixture {
            finished: true,
            clock: "FT".into(),
            home_score: 1,
            ..fixture()
        }],
        details_failed: true,
        ..Default::default()
    };
    let tick = |state: &mut Automatic, report, seconds| {
        state.tick(
            &player,
            &player.status(),
            &settings(),
            report,
            now + Duration::from_secs(seconds),
            START,
        );
    };
    let base = wait(&player, None);
    tick(&mut state, &pending, 0);
    assert!(state.handle.is_none());
    tick(&mut state, &live, 0);
    wait(&player, Some("AZ 0-0 FEY"));
    tick(&mut state, &pending, 1);
    wait(&player, Some("AZ 1-0 FEY"));
    tick(&mut state, &pending, 60);
    assert!(state.handle.is_some());
    tick(&mut state, &pending, 61);
    assert_eq!(wait(&player, None).playback_id, base.playback_id);
    tick(&mut state, &pending, 62);
    assert!(state.handle.is_none());
    tick(&mut state, &live, 63);
    wait(&player, Some("AZ 0-0 FEY"));
    tick(&mut state, &pending, 64);
    wait(&player, Some("AZ 1-0 FEY"));
    state.tick(
        &player,
        &player.status(),
        &MatchSchedule::default(),
        &pending,
        now,
        START,
    );
    assert_eq!(wait(&player, None).scene, "Base");
    tick(&mut state, &live, 65);
    wait(&player, Some("AZ 0-0 FEY"));
    tick(&mut state, &pending, 66);
    wait(&player, Some("AZ 1-0 FEY"));
    let mut other = Project::default();
    other.add_scene(text("Other".into(), false), 60_000);
    player.preview_at(other, 0, 0)?;
    let switched = wait(&player, None);
    assert_ne!(switched.playback_id, base.playback_id);
    tick(&mut state, &pending, 67);
    assert!(state.handle.is_none());
    assert_eq!(player.status().scene, "Other");
    player.stop();
    Ok(())
}

#[test]
fn dismissing_a_preempted_match_keeps_the_playlist_after_a_manual_scene() -> anyhow::Result<()> {
    use super::super::super::{LiveMatch, Options, Scores};
    use crate::held::{Held, Request};
    let player = output(60_000)?;
    let mut live = LiveMatch::new(
        egui::Context::default(),
        &player,
        Scores::default(),
        Options::default(),
    )?;
    let mut held = Held::default();
    let mut game = fixture();
    let status = wait(&player, None);
    let tick = |live: &mut LiveMatch, game: &Fixture, unix| {
        live.automatic.tick(
            &player,
            &player.status(),
            &settings(),
            &report(game),
            Instant::now(),
            unix,
        );
    };
    tick(&mut live, &game, START - 300);
    wait(&player, Some("05:00"));
    let insert = Interrupt {
        scene: text("Insert".into(), false),
        duration_ms: 10_000,
        slot: None,
    };
    assert!(player.schedule(status.playback_id, vec![insert]));
    wait(&player, Some("Insert"));
    assert!(live.automatic_active());
    live.dismiss_match();
    assert!(!live.automatic_active());
    assert!(player.status().scheduled);
    player.cancel_schedule();
    let request = Request {
        id: None,
        scene: text("Manual".into(), false),
    };
    assert!(held.show(&player, status.playback_id, request));
    wait(&player, Some("Manual"));
    live.automatic.stop();
    held.stop();
    assert_eq!(wait(&player, None).scene, "Base");
    tick(&mut live, &game, START - 20);
    assert!(!live.automatic_active());
    game.live = true;
    game.clock = "HT".into();
    tick(&mut live, &game, START + 2800);
    game.clock = "46".into();
    tick(&mut live, &game, START + 3600);
    assert!(!live.automatic_active());
    game.id = "2".into();
    tick(&mut live, &game, START + 3700);
    wait(&player, Some("AZ 0-0 FEY"));
    assert!(live.automatic_active());
    live.dismiss_match();
    assert_eq!(wait(&player, None).playback_id, status.playback_id);
    player.stop();
    Ok(())
}

#[test]
fn replay_clear_returns_to_the_latest_score_without_advancing_the_playlist() -> anyhow::Result<()> {
    let player = output(60_000)?;
    let mut state = Automatic::default();
    let mut game = Fixture {
        live: true,
        ..fixture()
    };
    let id = wait(&player, None).playback_id;
    state.tick(
        &player,
        &player.status(),
        &settings(),
        &report(&game),
        Instant::now(),
        START,
    );
    let frozen = wait(&player, Some("AZ 0-0 FEY"));
    let cue = Interrupt {
        scene: text("Replay".into(), false),
        duration_ms: 150,
        slot: None,
    };
    assert!(player.schedule_with_end(id, vec![cue], pixel_show::playback::SequenceEnd::Black));
    wait(&player, Some("Replay"));
    let start = Instant::now();
    while player.status().event_elapsed_ms != 150 {
        assert!(start.elapsed() < Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(player.status().frame.iter().all(|p| *p == [0; 3]));
    game.away_score = 1;
    state.tick(
        &player,
        &player.status(),
        &settings(),
        &report(&game),
        Instant::now(),
        START,
    );
    let back = wait(&player, Some("AZ 0-1 FEY"));
    assert_eq!(back.elapsed_ms, frozen.elapsed_ms);
    assert_eq!(back.playback_id, id);
    assert!(back.live_scene && !back.scheduled);
    player.stop();
    Ok(())
}

#[test]
fn live_board_allows_schedules_and_alerts_then_releases_only_its_handle() -> anyhow::Result<()> {
    let player = output(60_000)?;
    let mut state = Automatic::default();
    let mut game = Fixture {
        live: true,
        ..fixture()
    };
    let status = wait(&player, None);
    let tick = |state: &mut Automatic, game: &Fixture| {
        state.tick(
            &player,
            &player.status(),
            &settings(),
            &report(game),
            Instant::now(),
            START,
        );
    };
    tick(&mut state, &game);
    wait(&player, Some("AZ 0-0 FEY"));
    let cue = |label: &str, duration_ms| Interrupt {
        scene: text(label.into(), false),
        duration_ms,
        slot: None,
    };
    assert!(player.schedule(status.playback_id, vec![cue("Timed", 10_000)]));
    wait(&player, Some("Timed"));
    game.away_score = 1;
    tick(&mut state, &game);
    assert!(player.interrupt(cue("Alert", 200)));
    wait(&player, Some("Alert"));
    wait(&player, Some("Timed"));
    player.cancel_schedule();
    wait(&player, Some("AZ 0-1 FEY"));
    game.finished = true;
    tick(&mut state, &game);
    assert_eq!(wait(&player, None).playback_id, status.playback_id);
    let manual = player
        .show_live(status.playback_id, text("Manual".into(), false))
        .unwrap();
    game.finished = false;
    tick(&mut state, &game);
    assert!(state.handle.is_none() && manual.active());
    wait(&player, Some("Manual"));
    drop(manual);
    wait(&player, None);
    tick(&mut state, &game);
    wait(&player, Some("AZ 0-1 FEY"));
    state.tick(
        &player,
        &player.status(),
        &MatchSchedule::default(),
        &report(&game),
        Instant::now(),
        START,
    );
    wait(&player, None);
    player.pause();
    tick(&mut state, &game);
    assert!(state.handle.is_none());
    player.stop();
    Ok(())
}
