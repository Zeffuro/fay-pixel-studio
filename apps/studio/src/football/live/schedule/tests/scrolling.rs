use super::*;
use crate::i18n::Language;
use pixel_football::cards;

fn side(count: u32) -> Lineup {
    let starters = (1..=count)
        .map(|n| Starter {
            id: n.to_string(),
            number: if n == 3 { String::new() } else { n.to_string() },
            name: format!("P{n}"),
        })
        .collect();
    Lineup {
        formation: "4-3-3".into(),
        starters,
    }
}

#[test]
fn both_formations_then_numbered_groups_run_once_at_the_output_size() -> anyhow::Result<()> {
    let lang = I18n::new(Language::Dutch);
    let game = Fixture {
        home_id: "1".into(),
        away_id: "2".into(),
        ..fixture()
    };
    let mut report = report(&game);
    report.lettering = serde_json::from_value(json!({
        "banner_font": "hack", "banner_size": 11, "name_color": [0, 172, 0]
    }))?;
    report.lineups = Some(Ok(Arc::new([side(11), side(1)])));
    let mut registry = Registry::default();
    pixel_football::register(&mut registry)?;
    let mut durations = Vec::new();
    for size in [(64, 16), (32, 32), (16, 64)] {
        report.size = Some(size);
        let sequence = pregame(&report, &game, Some(&lang));
        let lines = [
            ("1", " AZ · Formatie 4-3-3"),
            ("2", " FEY · Formatie 4-3-3"),
            ("1", " AZ · Opstelling 1: P1  ·  2: P2  ·  P3  ·  4: P4"),
            ("1", " 5: P5  ·  6: P6  ·  7: P7  ·  8: P8"),
            ("1", " 9: P9  ·  10: P10  ·  11: P11"),
            ("2", " FEY · Opstelling 1: P1"),
        ];
        assert_eq!(sequence.len(), lines.len() + 1);
        for (i, (club, text)) in lines.into_iter().enumerate() {
            let (scene, duration) = &sequence[i];
            let settings = &scene.layers[0].settings;
            assert_eq!(settings["club_id"], club);
            assert_eq!(settings["ticker_parts"], json!([{"art": "badge"}, text]));
            assert_eq!(settings["name_color"], json!([0, 172, 0]));
            assert_eq!(settings["banner_font"], "hack");
            assert_eq!(settings["banner_size"], 11);
            let speed = if i < 2 { 350 } else { 330 };
            let pass = cards::ticker_pass_ms(settings, speed, size).unwrap();
            assert_eq!(settings["duration_ms"], pass);
            assert_eq!(*duration, pass + 280);
            let source = scene.prepare(&registry, size)?;
            let mut canvas = Canvas::default();
            for time in [0, pass - 1, *duration - 1] {
                source.render(time, &mut canvas);
                assert!(canvas.rgb.iter().all(|pixel| *pixel == [0; 3]));
            }
            source.render(400, &mut canvas);
            assert!(canvas.rgb.iter().any(|pixel| *pixel != [0; 3]));
            assert!((1..=3).any(|n| {
                source.render(pass * n / 4, &mut canvas);
                canvas
                    .rgb
                    .iter()
                    .any(|&[r, g, b]| r == 0 && b == 0 && (1..=172).contains(&g))
            }));
        }
        assert_eq!(sequence[6].0.name, "AZ 0-0 FEY");
        assert_eq!(sequence[6].1, 8000);
        durations.push(sequence[0].1);
    }
    assert!(durations[0] > durations[1] && durations[1] > durations[2]);
    Ok(())
}

#[test]
fn unavailable_or_unrelated_rosters_show_placeholders_and_reload_after_the_board() {
    let lang = I18n::new(Language::English);
    let game = fixture();
    let mut report = report(&game);
    report.lineups = Some(Err(()));
    let original = pregame(&report, &game, Some(&lang));
    let labels = original[..4]
        .iter()
        .map(|(s, _)| s.layers[0].settings["ticker_parts"][1].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        labels,
        [
            " AZ · Formation Unknown",
            " FEY · Formation Unknown",
            " AZ · Lineup Unknown",
            " FEY · Lineup Unknown"
        ]
    );
    let now = Instant::now();
    let mut run = Run::new(&game, Phase::Warmup, now);
    let mut at = |report: &feed::Report, ms| {
        run.scene(
            &game,
            report,
            &settings(),
            &lang,
            now + Duration::from_millis(ms),
            START - 300,
        )
        .unwrap()
    };
    assert_eq!(at(&report, 5999).name, "05:00");
    assert_eq!(at(&report, 6000), original[0].0);
    report.lineups = Some(Ok(Arc::new([side(5), Lineup::default()])));
    let other = Fixture {
        league: "other".into(),
        ..game.clone()
    };
    assert_eq!(pregame(&report, &other, Some(&lang))[..4], original[..4]);
    let mut cursor = 6000;
    for (scene, duration) in original {
        assert_eq!(at(&report, cursor), scene);
        cursor += duration;
        assert_eq!(at(&report, cursor - 1), scene);
    }
    assert_eq!(at(&report, cursor).name, "05:00");
    let next = pregame(&report, &game, Some(&lang));
    assert_eq!(at(&report, cursor + 6000), next[0].0);
    assert_eq!(
        next[0].0.layers[0].settings["ticker_parts"][1],
        " AZ · Formation 4-3-3"
    );
    assert_eq!(
        next[4].0.layers[0].settings["ticker_parts"][1],
        " FEY · Lineup Unknown"
    );
}

#[test]
fn long_unicode_names_split_before_the_ticker_limit_without_losing_starters() -> anyhow::Result<()>
{
    let lang = I18n::new(Language::English);
    let game = fixture();
    let mut report = report(&game);
    let mut home = side(11);
    for player in &mut home.starters {
        player.name = "é".repeat(80);
        player.number.clear();
    }
    report.lineups = Some(Ok(Arc::new([home, Lineup::default()])));
    let sequence = pregame(&report, &game, Some(&lang));
    let mut total = 0;
    let mut registry = Registry::default();
    pixel_football::register(&mut registry)?;
    for (scene, _) in &sequence[2..sequence.len() - 2] {
        let label = scene.layers[0].settings["ticker_parts"][1]
            .as_str()
            .unwrap();
        total += label.matches('é').count();
        scene.prepare(&registry, (64, 16))?;
    }
    assert_eq!(total, 880);
    assert_ne!(sequence[3].0, sequence[4].0);
    Ok(())
}

#[test]
fn scheduled_insert_suspends_the_scroll_but_the_preboard_deadline_wins() -> anyhow::Result<()> {
    let player = output(60_000)?;
    let mut state = Automatic::default();
    let report = report(&fixture());
    let now = Instant::now();
    let tick = |state: &mut Automatic, status: &Snapshot, seconds| {
        state.tick(
            &player,
            status,
            &settings(),
            &report,
            now + Duration::from_secs(seconds),
            START - 300 + seconds as i64,
        );
    };
    let status = wait(&player, None);
    tick(&mut state, &status, 0);
    tick(&mut state, &wait(&player, Some("05:00")), 6);
    let first = wait(&player, Some("Formation · AZ"));
    let insert = Interrupt {
        scene: text("Insert".into(), false),
        duration_ms: 10_000,
        slot: None,
    };
    assert!(player.schedule(status.playback_id, vec![insert]));
    tick(&mut state, &wait(&player, Some("Insert")), 7);
    player.cancel_schedule();
    tick(&mut state, &wait(&player, Some("Formation · AZ")), 100);
    assert_eq!(state.handle.as_ref().unwrap().1.name, "Formation · AZ");
    tick(&mut state, &player.status(), 180);
    let board = wait(&player, Some("AZ 0-0 FEY"));
    assert_eq!(board.elapsed_ms, first.elapsed_ms);
    assert!(board.live_scene);
    player.stop();
    Ok(())
}
