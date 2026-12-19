use super::*;

#[test]
fn whistle_from_matching_summary_reaches_primary_and_followed_boards() {
    let mut summary = Summary::default();
    let game = Fixture {
        id: "1".into(),
        period: 1,
        live: true,
        clock: "HT".into(),
        ..Default::default()
    };
    let mut report = Report {
        game: Some(game.clone()),
        rows: vec![super::super::Row {
            game: Some(game.clone()),
            ..Default::default()
        }],
        ..Default::default()
    };
    summary.select(&mut report);
    let data = live::Summary {
        game: Fixture {
            whistle: Some(live::Whistle {
                period: 1,
                clock: "45+5'".into(),
            }),
            ..game.clone()
        },
        ..Default::default()
    };
    assert!(summary.games[0].receive(Some(data), Instant::now()));
    summary.publish(&mut report);
    for now in [
        report.game.as_ref().unwrap(),
        report.rows[0].game.as_ref().unwrap(),
    ] {
        let scene = super::super::board(now);
        assert_eq!(scene.layers[0].settings["clock"], "HT");
        assert_eq!(scene.layers[0].settings["whistle"], "45+5'");
    }
    report.game = Some(Fixture {
        period: 2,
        clock: "46'".into(),
        ..game
    });
    summary.select(&mut report);
    assert!(report.game.unwrap().whistle.is_none());
    assert!(report.rows[0].game.as_ref().unwrap().whistle.is_none());
}

#[test]
fn diagnostics_keep_both_corners_when_the_feed_later_adds_ids() {
    let mut summary = Summary::default();
    let game = Fixture {
        id: "2".into(),
        live: true,
        ..Default::default()
    };
    let mut report = Report {
        game: Some(game.clone()),
        ..Default::default()
    };
    summary.select(&mut report);
    let entry = &mut summary.games[0];
    let corner = |id: &str| Event {
        id: id.into(),
        clock: "2'".into(),
        detail: "Corner, Away.".into(),
        ..Default::default()
    };
    let mut data = live::Summary {
        game,
        events: vec![corner("seq:32"), corner("seq:33")],
        ..Default::default()
    };
    entry.receive(Some(data.clone()), Instant::now());
    assert_eq!(entry.activity.len(), 3);
    data.events = vec![corner("123"), corner("124")];
    entry.receive(Some(data), Instant::now());
    assert_eq!(entry.activity.len(), 3);
}

#[test]
fn checkpoints_coalesce_and_only_use_fresh_live_reports() {
    let mut summary = Summary::default();
    let mut game = Fixture {
        id: "1".into(),
        live: true,
        period: 1,
        ..Default::default()
    };
    let mut report = Report {
        game: Some(game.clone()),
        ..Default::default()
    };
    summary.select(&mut report);
    let now = Instant::now();
    let at = |s| now + Duration::from_secs(s);
    let receive = |summary: &mut Summary, game: &Fixture, time| {
        let data = live::Summary {
            game: game.clone(),
            json: Some(Arc::new("{}".into())),
            ..Default::default()
        };
        assert!(summary.games[0].receive(Some(data), at(time)));
    };
    receive(&mut summary, &game, 0);
    assert!(summary.checkpoint(now).is_some());
    assert!(summary.checkpoint(now).is_none());
    receive(&mut summary, &game, 15);
    assert!(summary.checkpoint(at(15)).is_none());
    game.home_score = 1;
    receive(&mut summary, &game, 30);
    assert!(summary.checkpoint(at(30)).is_some());
    game.period = 2;
    receive(&mut summary, &game, 45);
    assert!(summary.checkpoint(at(45)).is_some());
    receive(&mut summary, &game, 105);
    assert!(summary.checkpoint(at(105)).is_some());
    receive(&mut summary, &game, 165);
    assert!(summary.checkpoint(at(230)).is_none());
    receive(&mut summary, &game, 235);
    summary.games[0].receive(None, at(236));
    assert!(summary.checkpoint(at(236)).is_none());
    receive(&mut summary, &game, 240);
    summary.games[0].game.live = false;
    assert!(summary.checkpoint(at(240)).is_none());
}

#[test]
fn live_clock_recovers_from_same_period_only_and_keeps_newer_board_readings() {
    let mut summary = Summary::default();
    let mut game = Fixture {
        id: "1".into(),
        live: true,
        period: 3,
        ..Default::default()
    };
    let mut report = Report {
        game: Some(game.clone()),
        ..Default::default()
    };
    summary.select(&mut report);
    let board = |report: &Report| {
        super::super::board(report.game.as_ref().unwrap())
            .layers
            .remove(0)
            .settings
    };
    assert_eq!(board(&report)["clock"], "--");
    let mut data = live::Summary {
        game: game.clone(),
        ..Default::default()
    };
    data.stats.period = 3;
    data.events.push(Event {
        clock: "102'".into(),
        period: 3,
        ..Default::default()
    });
    assert!(summary.games[0].receive(Some(data), Instant::now()));
    summary.publish(&mut report);
    assert_eq!(board(&report)["clock"], "102'");
    assert_eq!(board(&report)["period"], 3);
    for (clock, period, expected) in [
        ("104'", 3, "104'"),
        ("", 3, "104'"),
        ("", 4, "--"),
        ("HT", 4, "HT"),
    ] {
        game.clock = clock.into();
        game.period = period;
        report.game = Some(game.clone());
        summary.select(&mut report);
        assert_eq!(board(&report)["clock"], expected);
    }
    assert!(board(&report)["period"].is_null());
    game.id = "2".into();
    game.clock.clear();
    report.game = Some(game);
    summary.select(&mut report);
    assert_eq!(board(&report)["clock"], "--");
}

#[test]
fn only_enabled_unsuppressed_finals_can_hold_the_active_board_after_midnight() {
    use super::super::{State, plan::Secondary};
    let mut state = State::default();
    let game = Fixture {
        id: "1".into(),
        finished: true,
        ..Default::default()
    };
    let mut delay = Duration::from_secs(60);
    let now = Instant::now();
    let offline = |_: &Fixture| anyhow::bail!("offline");
    let events = [(game.clone(), vec![MatchEvent::Final])];
    let notices = state
        .summary
        .tick(&mut state.report, now, false, &mut delay, offline, &events);
    assert!(notices.is_empty());
    state.summary.select(&mut state.report);
    assert!(state.report.game.is_none() && state.report.rows.is_empty());
    assert!(state.snapshot().pending_finals.is_empty());
    state.finishing.insert(game.id.clone(), Secondary::Full);
    assert_eq!(state.snapshot().pending_finals, std::slice::from_ref(&game));
    state.muted = true;
    assert!(state.snapshot().pending_finals.is_empty());
    state.muted = false;
    state.options.end = false;
    assert!(state.snapshot().pending_finals.is_empty());
    state.options.end = true;
    state.finishing.insert(game.id.clone(), Secondary::Silent);
    assert!(state.snapshot().pending_finals.is_empty());
    state.finishing.insert(game.id.clone(), Secondary::Full);
    let end = now + Duration::from_secs(60);
    let notices = state
        .summary
        .tick(&mut state.report, end, false, &mut delay, offline, &[]);
    assert_eq!(notices[0].event, MatchEvent::Final);
    assert_eq!(notices[0].game, game);
    assert!(state.snapshot().pending_finals.is_empty());
}

#[test]
fn diagnostics_are_shared_bounded_and_isolated_across_team_changes_and_failures() {
    let mut summary = Summary::default();
    let game = Fixture {
        id: "1".into(),
        home_id: "home".into(),
        away_id: "away".into(),
        away_score: 2,
        ..Default::default()
    };
    let mut report = Report {
        game: Some(game.clone()),
        ..Default::default()
    };
    summary.select(&mut report);
    let now = Instant::now();
    let json = Arc::new("{}".to_owned());
    let mut data = live::Summary {
        game,
        json: Some(json.clone()),
        ..Default::default()
    };
    data.events.push(Event {
        detail: "First play".into(),
        ..Default::default()
    });
    assert!(summary.games[0].receive(Some(data.clone()), now));
    summary.publish(&mut report);
    assert!(Arc::ptr_eq(
        report.summary.as_ref().unwrap().json.as_ref().unwrap(),
        &json
    ));
    assert_eq!(report.activity.len(), 2);
    assert!(report.activity[1].contains("0–2"));
    let original = report.activity.clone();
    assert!(summary.games[0].receive(Some(data.clone()), now));
    summary.publish(&mut report);
    assert!(Arc::ptr_eq(&original, &report.activity));
    data.events.extend((0..HISTORY).map(|i| Event {
        detail: format!("Play {i}"),
        ..Default::default()
    }));
    assert!(summary.games[0].receive(Some(data.clone()), now));
    summary.publish(&mut report);
    assert_eq!(report.activity.len(), HISTORY);
    assert!(report.activity[0].ends_with("Play 499"));
    assert_eq!(original.len(), 2);
    data.game.home_id = "other".into();
    assert!(!summary.games[0].receive(Some(data.clone()), now));
    summary.publish(&mut report);
    assert!(report.details_failed);
    assert_eq!(report.activity.len(), HISTORY);
    assert!(!summary.games[0].receive(None, now + Duration::from_secs(101)));
    summary.publish(&mut report);
    assert!(report.summary.is_none() && report.activity.is_empty());
    report.game = Some(data.game.clone());
    summary.select(&mut report);
    assert!(summary.games[0].receive(Some(data), now));
    report.game.as_mut().unwrap().home_id = "home".into();
    summary.select(&mut report);
    assert!(report.summary.is_none() && report.activity.is_empty());
}

#[test]
fn a_complete_prematch_lineup_keeps_the_baseline_for_the_first_booking() {
    let mut summary = Summary::default();
    let mut report = Report {
        game: Some(Fixture {
            id: "1".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    summary.select(&mut report);
    let entry = &mut summary.games[0];
    let start = Instant::now();
    let mut data = live::Summary {
        game: entry.game.clone(),
        ..Default::default()
    };
    assert!(entry.receive(Some(data.clone()), start));
    entry.tracking.observe(&entry.game, &[], Some(&data), start);
    let now = start + Duration::from_secs(300);
    entry.game.live = true;
    data.game.live = true;
    data.events.push(pixel_football::archive::Event {
        kind: pixel_football::archive::Kind::Red,
        ..Default::default()
    });
    assert!(entry.receive(Some(data.clone()), now));
    assert_eq!(
        entry
            .tracking
            .observe(&entry.game, &[], Some(&data), now)
            .len(),
        1
    );
}

#[test]
fn lineups_discard_inflight_matches_and_retry_after_provider_failure() {
    let mut summary = Summary::default();
    let mut report = Report {
        game: Some(Fixture {
            id: "1".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut delay = Duration::from_secs(30);
    let now = Instant::now();
    summary.select(&mut report);
    summary.tick(
        &mut report,
        Instant::now(),
        false,
        &mut delay,
        |game| {
            Ok(live::Summary {
                game: game.clone(),
                ..Default::default()
            })
        },
        &[],
    );
    assert_eq!(delay, Duration::from_millis(250));
    report.game.as_mut().unwrap().id = "2".into();
    summary.select(&mut report);
    let wait = |summary: &mut Summary| {
        while summary.jobs.iter().any(|j| !j.task.is_finished()) {
            assert!(now.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    wait(&mut summary);
    summary.tick(
        &mut report,
        Instant::now(),
        false,
        &mut delay,
        |_| anyhow::bail!("offline"),
        &[],
    );
    assert!(report.lineups.is_none());
    wait(&mut summary);
    summary.tick(
        &mut report,
        Instant::now(),
        false,
        &mut delay,
        |_| unreachable!(),
        &[],
    );
    assert_eq!(report.lineups, Some(Err(())));
    assert!(summary.jobs.is_empty());
    summary.tick(
        &mut report,
        Instant::now(),
        true,
        &mut delay,
        |game| {
            Ok(live::Summary {
                game: game.clone(),
                ..Default::default()
            })
        },
        &[],
    );
    wait(&mut summary);
    summary.tick(
        &mut report,
        Instant::now(),
        false,
        &mut delay,
        |_| unreachable!(),
        &[],
    );
    assert!(matches!(report.lineups, Some(Ok(_))));
    report.game.as_mut().unwrap().home_score = 1;
    summary.select(&mut report);
    assert!(report.lineups.is_some());
    report.game = None;
    summary.select(&mut report);
    assert!(report.lineups.is_none());
}
