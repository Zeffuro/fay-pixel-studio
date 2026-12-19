use super::*;
use chrono::TimeZone;
use pixel_core::{Canvas, Registry};
use pixel_football::live::{Lineup, Starter};
use pixel_show::{Project, playback::Interrupt};
use std::sync::Arc;

mod resume;
mod scrolling;

const START: i64 = 1_800_000_000;

impl Automatic {
    fn tick(
        &mut self,
        player: &Playback,
        status: &Snapshot,
        settings: &MatchSchedule,
        report: &feed::Report,
        now: Instant,
        unix: i64,
    ) {
        thread_local! {
            static LANG: I18n = I18n::new(crate::i18n::Language::English);
        }
        LANG.with(|lang| self.update(player, status, settings, report, lang, (now, unix)));
    }
}

#[test]
fn timing_fields_accept_legacy_hours_and_whole_announcement_seconds() {
    assert_eq!(duration_parts(54_000), [15, 0, 0]);
    assert_eq!(duration_parts(120), [0, 2, 0]);
    assert_eq!(duration_parts(54_198), [15, 3, 18]);
    assert_eq!(duration_input("03", 59), Some(3.));
    assert_eq!(duration_input("60", 59), None);
    assert_eq!(duration_input("1000", 999), None);
    assert_eq!(announcement_input("10.0"), Some(10.));
    assert_eq!(announcement_input("10,0"), Some(10.));
    for input in ["0", "10.5", "121", "NaN"] {
        assert_eq!(announcement_input(input), None);
    }
}

#[test]
fn countdown_renders_the_remaining_time_at_kickoff_and_clamps_overruns() -> anyhow::Result<()> {
    let lang = I18n::new(crate::i18n::Language::English);
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    let game = fixture();
    let now = Instant::now();
    let mut run = Run::new(&game, Phase::Warmup, now);
    let mut frame = |remaining, label| -> anyhow::Result<_> {
        let scene = run
            .scene(
                &game,
                &report(&game),
                &settings(),
                &lang,
                now,
                START - remaining,
            )
            .unwrap();
        assert_eq!(scene.name, label);
        assert_eq!(scene.layers[0].settings["text"], label);
        let mut canvas = Canvas::default();
        scene.prepare(&registry, (64, 16))?.render(0, &mut canvas);
        assert!(canvas.rgb.iter().any(|pixel| *pixel != [0; 3]));
        Ok(canvas.rgb)
    };
    frame(3604, "01:00:04")?;
    assert_ne!(frame(260, "04:20")?, frame(259, "04:19")?);
    assert_eq!(frame(-5, "00:00")?, frame(0, "00:00")?);
    Ok(())
}

#[test]
fn future_match_only_joins_schedule_during_the_configured_lead() {
    let mut report = report(&fixture());
    report.rows[0].next = report.rows[0].game.take();
    let options = settings();
    assert!(select(&report, &options, START - 86400).is_none());
    assert_eq!(
        select(&report, &options, START - 1).unwrap().1,
        Phase::Board
    );
}

fn fixture() -> Fixture {
    Fixture {
        id: "1".into(),
        home: "AZ".into(),
        away: "FEY".into(),
        kickoff_unix: START,
        kickoff: "20:00".into(),
        status: "STATUS_SCHEDULED".into(),
        ..Default::default()
    }
}

fn report(game: &Fixture) -> feed::Report {
    let mut report = feed::Report::default();
    report.rows.push(feed::Row {
        game: Some(game.clone()),
        ..Default::default()
    });
    report.game = Some(game.clone());
    report
}

fn settings() -> MatchSchedule {
    MatchSchedule {
        enabled: true,
        ..Default::default()
    }
}

#[test]
fn kickoff_boundaries_delays_and_cancellations() {
    let mut game = fixture();
    let phase =
        |game: &Fixture, delta| select(&report(game), &settings(), START + delta).map(|p| p.1);
    assert_eq!(phase(&game, -301), Some(Phase::Announcement));
    assert_eq!(phase(&game, -300), Some(Phase::Warmup));
    assert_eq!(phase(&game, -121), Some(Phase::Warmup));
    assert_eq!(phase(&game, -120), Some(Phase::Board));
    assert_eq!(phase(&game, 900), Some(Phase::Board));
    assert_eq!(phase(&game, 901), None);
    game.status = "STATUS_POSTPONED".into();
    assert_eq!(phase(&game, -60), None);
    game.live = true;
    assert_eq!(phase(&game, 1800), Some(Phase::Board));
    game.clock = "HT".into();
    assert_eq!(phase(&game, 2800), None);
    let other = Fixture {
        id: "2".into(),
        live: true,
        ..fixture()
    };
    let mut multiple = report(&game);
    multiple.rows.extend(report(&other).rows);
    assert_eq!(
        select(&multiple, &settings(), START + 2800),
        Some((&other, Phase::Board))
    );
}

#[test]
fn warmup_refreshes_rosters_at_loop_boundary_and_renders_all_cards() -> anyhow::Result<()> {
    let lang = I18n::new(crate::i18n::Language::English);
    let options = MatchSchedule {
        scrolling_lineups: false,
        ..settings()
    };
    let game = fixture();
    let mut report = report(&game);
    let now = Instant::now();
    let mut run = Run::new(&game, Phase::Warmup, now);
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    pixel_football::register(&mut registry)?;
    let tick = |run: &mut Run, report: &feed::Report, seconds: u64| {
        run.scene(
            &game,
            report,
            &options,
            &lang,
            now + Duration::from_secs(seconds),
            START - 300 + seconds as i64,
        )
        .unwrap()
    };
    assert_eq!(tick(&mut run, &report, 0).name, "05:00");
    assert_eq!(tick(&mut run, &report, 5).name, "04:55");
    assert_eq!(tick(&mut run, &report, 6).name, "AZ 0-0 FEY");
    let side = Lineup {
        formation: "4-3-3".into(),
        starters: vec![Starter {
            id: "7".into(),
            number: "1".into(),
            name: "Keeper".into(),
        }],
    };
    report.lineups = Some(Ok(Arc::new([side.clone(), side])));
    assert_eq!(tick(&mut run, &report, 13).name, "AZ 0-0 FEY");
    assert_eq!(tick(&mut run, &report, 14).name, "04:46");
    for (second, name) in [
        (20, "AZ 4-3-3"),
        (23, "FEY 4-3-3"),
        (26, "AZ  Keeper"),
        (29, "FEY  Keeper"),
        (31, "AZ 0-0 FEY"),
    ] {
        let scene = tick(&mut run, &report, second);
        assert_eq!(scene.name, name);
        let mut canvas = Canvas::default();
        scene.prepare(&registry, (64, 16))?.render(0, &mut canvas);
        assert!(canvas.rgb.iter().any(|pixel| *pixel != [0; 3]));
    }
    let mut different = game.clone();
    different.id = "3".into();
    assert_eq!(pregame(&report, &different, None).len(), 1);
    Ok(())
}

#[test]
fn pregame_reports_missing_away_data_in_the_correct_order() -> anyhow::Result<()> {
    let game = fixture();
    let mut report = report(&game);
    let home = Lineup {
        formation: "4-3-3".into(),
        starters: vec![Starter {
            id: "10".into(),
            number: "7".into(),
            name: "Bekend".into(),
        }],
    };
    report.lineups = Some(Ok(Arc::new([home, Lineup::default()])));
    let program = pregame(&report, &game, None);
    assert_eq!(
        program
            .iter()
            .map(|(scene, _)| scene.name.as_str())
            .collect::<Vec<_>>(),
        [
            "AZ 4-3-3",
            "FEY  Formation ?",
            "AZ  Bekend",
            "FEY  XI ?",
            "AZ 0-0 FEY"
        ]
    );
    assert_eq!(program[2].0.layers[0].settings["cards"][0]["number"], "7");
    let mut registry = Registry::default();
    pixel_football::register(&mut registry)?;
    for (scene, _) in program {
        for size in [(64, 16), (32, 32)] {
            let mut canvas = Canvas::default();
            scene.prepare(&registry, size)?.render(0, &mut canvas);
            assert!(canvas.rgb.iter().any(|pixel| *pixel != [0; 3]));
        }
    }
    report.lineups = Some(Err(()));
    assert_eq!(pregame(&report, &game, None).len(), 1);
    let mut second = game.clone();
    second.id = "2".into();
    second.home_id = "22".into();
    second.kickoff_unix -= 60;
    let side = Lineup {
        formation: "4-4-2".into(),
        ..Default::default()
    };
    report.rows.push(feed::Row {
        game: Some(second.clone()),
        lineup: Some(Arc::new([side, Lineup::default()])),
        ..Default::default()
    });
    let (selected, _) = select(&report, &settings(), START - 300).unwrap();
    assert_eq!(pregame(&report, selected, None)[0].0.name, "AZ 4-4-2");
    second.home_id = "33".into();
    assert_eq!(pregame(&report, &second, None).len(), 1);
    Ok(())
}

fn output(duration_ms: u64) -> anyhow::Result<Playback> {
    output_at(duration_ms, 0)
}

fn output_at(duration_ms: u64, offset: u64) -> anyhow::Result<Playback> {
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    pixel_football::register(&mut registry)?;
    let player = Playback::new(Arc::new(registry));
    let mut doc = Project::default();
    doc.add_scene(text("Base".into(), false), duration_ms);
    doc.playlist_mut().looped = true;
    player.preview_at(doc, 0, offset)?;
    Ok(player)
}

fn wait(player: &Playback, event: Option<&str>) -> Snapshot {
    let start = Instant::now();
    loop {
        let status = player.status();
        if status.event.as_deref() == event && !status.frame.is_empty() && status.duration_ms > 0 {
            return status;
        }
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "{event:?}: {:?} {:?}",
            status.event,
            status.error
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn manual_fixture_suppresses_only_the_automatic_announcement() -> anyhow::Result<()> {
    let player = output(60_000)?;
    let mut status = wait(&player, None);
    status.playlist_kinds = Arc::new(vec![crate::football::prematch::ID.into()]);
    let mut automatic = Automatic::default();
    let now = Instant::now();
    let report = report(&fixture());
    status.elapsed_ms = 59_999;
    automatic.tick(&player, &status, &settings(), &report, now, START - 3600);
    status.elapsed_ms = 0;
    automatic.tick(&player, &status, &settings(), &report, now, START - 3599);
    assert!(automatic.handle.is_none());
    automatic.tick(&player, &status, &settings(), &report, now, START - 300);
    wait(&player, Some("05:00"));
    Ok(())
}

#[test]
fn same_kickoff_can_receive_a_corrected_announcement_and_a_new_output_size() {
    let lang = I18n::new(crate::i18n::Language::English);
    let now = Instant::now();
    let mut game = fixture();
    let mut report = report(&game);
    let mut run = Run::new(&game, Phase::Announcement, now);
    let options = MatchSchedule {
        prematch_seconds: 1,
        ..settings()
    };
    let original = run
        .scene(&game, &report, &options, &lang, now, START - 3600)
        .unwrap();
    game.home = "PSV".into();
    let corrected = run
        .scene(
            &game,
            &report,
            &options,
            &lang,
            now + Duration::from_secs(2),
            START - 3598,
        )
        .unwrap();
    assert_ne!(
        original.layers[0].settings["ticker_parts"],
        corrected.layers[0].settings["ticker_parts"]
    );
    let updated = now + Duration::from_secs(2);
    assert_eq!(run.started, updated);
    let duration = corrected.layers[0].settings["duration_ms"]
        .as_u64()
        .unwrap();
    assert!(
        run.scene(
            &game,
            &report,
            &options,
            &lang,
            updated + Duration::from_millis(duration),
            START - 3590
        )
        .is_some()
    );
    assert!(
        run.scene(
            &game,
            &report,
            &options,
            &lang,
            updated + Duration::from_millis(duration + 200),
            START - 3589
        )
        .is_none()
    );
    report.size = Some((16, 64));
    let portrait = run
        .scene(&game, &report, &options, &lang, now, START - 3600)
        .unwrap();
    assert_eq!(portrait.layers[0].settings["banner_size"], 16);
}

#[test]
fn announcements_play_once_per_wrap_and_yield_to_countdown() -> anyhow::Result<()> {
    let player = output(200)?;
    let mut state = Automatic::default();
    let now = Instant::now();
    let kickoff = Local
        .with_ymd_and_hms(2026, 12, 14, 20, 0, 0)
        .single()
        .unwrap()
        .timestamp();
    let report = report(&Fixture {
        kickoff_unix: kickoff,
        ..fixture()
    });
    let options = MatchSchedule {
        prematch_seconds: 12,
        ..settings()
    };
    let status = wait(&player, None);
    state.tick(&player, &status, &options, &report, now, kickoff - 3300);
    assert!(state.handle.is_none());
    while state.handle.is_none() {
        assert!(now.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(5));
        state.tick(
            &player,
            &player.status(),
            &options,
            &report,
            now,
            kickoff - 3300,
        );
    }
    let announcement = Some("AZ - FEY  14-12-2026 20:00");
    let status = wait(&player, announcement);
    let cue = Interrupt {
        scene: text("Insert".into(), false),
        duration_ms: 10_000,
        slot: None,
    };
    assert!(player.schedule(status.playback_id, vec![cue]));
    let insert = wait(&player, Some("Insert"));
    state.tick(
        &player,
        &insert,
        &options,
        &report,
        now + Duration::from_secs(1),
        kickoff - 3299,
    );
    player.cancel_schedule();
    let status = wait(&player, announcement);
    state.tick(
        &player,
        &status,
        &options,
        &report,
        now + Duration::from_secs(30),
        kickoff - 3270,
    );
    state.tick(
        &player,
        &status,
        &options,
        &report,
        now + Duration::from_secs(40),
        kickoff - 3260,
    );
    assert!(state.handle.is_some());
    let later = now + Duration::from_secs(41);
    state.tick(&player, &status, &options, &report, later, kickoff - 3259);
    let status = wait(&player, None);
    state.tick(&player, &status, &options, &report, later, kickoff - 3258);
    assert!(state.handle.is_none());
    state.tick(&player, &status, &options, &report, later, kickoff - 300);
    wait(&player, Some("05:00"));
    player.stop();
    Ok(())
}

#[test]
fn rescheduled_kickoff_replaces_the_preview_and_a_final_blocks_stale_rows() -> anyhow::Result<()> {
    let player = output(200)?;
    let mut state = Automatic::default();
    let unix = Local
        .with_ymd_and_hms(2026, 12, 14, 22, 30, 0)
        .single()
        .unwrap()
        .timestamp();
    let options = MatchSchedule {
        prematch_lead_seconds: 900,
        ..settings()
    };
    let mut game = Fixture {
        kickoff_unix: unix + 3300,
        ..fixture()
    };
    let tick = |state: &mut Automatic, game: &Fixture| {
        state.tick(
            &player,
            &player.status(),
            &options,
            &report(game),
            Instant::now(),
            unix,
        );
    };
    let preview = |state: &mut Automatic, game: &Fixture, label| {
        let start = Instant::now();
        while state.handle.is_none() {
            assert!(start.elapsed() < Duration::from_secs(3));
            tick(state, game);
            std::thread::sleep(Duration::from_millis(5));
        }
        wait(&player, Some(label));
    };
    wait(&player, None);
    preview(&mut state, &game, "AZ - FEY  14-12-2026 23:25");
    game.kickoff_unix = unix + 7200;
    tick(&mut state, &game);
    assert_eq!(wait(&player, None).scene, "Base");
    preview(&mut state, &game, "AZ - FEY  15-12-2026 00:30");
    game.kickoff_unix = unix + 600;
    tick(&mut state, &game);
    wait(&player, Some("10:00"));
    game.finished = true;
    tick(&mut state, &game);
    assert_eq!(wait(&player, None).scene, "Base");
    let mut stale = report(&game);
    stale.rows.push(feed::Row {
        game: Some(Fixture {
            finished: false,
            kickoff_unix: unix + 7200,
            ..game
        }),
        ..Default::default()
    });
    assert!(select(&stale, &options, unix).is_none());
    player.stop();
    Ok(())
}
