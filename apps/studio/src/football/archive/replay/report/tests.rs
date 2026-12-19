use super::super::{Mode, Player};
use super::*;
use pixel_core::{Canvas, Registry};
use pixel_football::archive::PeriodTiming;

fn game() -> Match {
    let mut m = Match {
        formations: ["4-4-2".into(), "4-3-3".into()],
        players: vec![Player {
            name: "Jan".into(),
            jersey: "4".into(),
            starter: true,
            ..Default::default()
        }],
        stats: vec![
            ["Corners".into(), "9".into(), "6".into()],
            ["Fouls".into(), "0".into(), "".into()],
        ],
        stat_keys: vec!["wonCorners".into(), "foulsCommitted".into()],
        ..Default::default()
    };
    m.game.home = "RED".into();
    m.game.away = "BLU".into();
    m.game.home_id = "975000391".into();
    m.game.away_id = "975000392".into();
    m.game.home_score = 3;
    m.game.away_score = 1;
    m.game.finished = true;
    m.timing[0] = PeriodTiming {
        end_clock: "45+3'".into(),
        announced_minutes: Some(2),
    };
    m.timing[1].end_clock = "90+7'".into();
    m
}

fn settings(cue: &Interrupt) -> &Value {
    &cue.scene.layers[0].settings
}

fn report(size: (u32, u32)) -> Options {
    let mut opt = Options {
        mode: Mode::Summary,
        presentation: ron::from_str("(mode:Ticker,speed:38)").unwrap(),
        symbols: serde_json::from_value(json!({
            "corner": {"icon": [127, 127, 127, 127, 127, 127, 127], "color": [209, 113, 68]}
        }))
        .unwrap(),
        ..Default::default()
    };
    opt.presentation.size = Some(size);
    opt
}

#[test]
fn report_scrolls_badges_starting_teams_times_and_each_teams_own_stats() -> anyhow::Result<()> {
    let mut registry = Registry::default();
    pixel_football::register(&mut registry)?;
    let m = game();
    for size in [(64, 16), (32, 32)] {
        let cues = report(size).build(&m);
        let value = |i: usize| settings(&cues[i]);
        assert_eq!(cues.len(), 9);
        assert_eq!(value(0)["home_id"], m.game.home_id);
        assert_eq!(value(0)["away_id"], m.game.away_id);
        assert_eq!(
            value(0)["ticker_parts"],
            json!([{"art": "home_badge"}, " 3 - 1 ", {"art": "away_badge"}, {"gap": 10}])
        );
        assert_eq!(value(1)["ticker_parts"][1], " RED · 4-4-2");
        assert_eq!(value(2)["ticker_parts"][1], " BLU · 4-3-3");
        assert_eq!(value(3)["ticker_parts"][1], " RED · XI");
        assert_eq!(value(4)["cards"][0]["name"], "Jan");
        assert_eq!(
            value(5)["ticker_parts"],
            json!(["1H +2m  45+3'", {"gap": 10}, "2H  90+7'"])
        );
        assert_eq!(
            value(6)["ticker_parts"],
            json!([
                {"art": "badge"}, " RED  ",
                {"art": "icon:corner"}, " Corners: 9",
                {"gap": 10}, {"art": "icon:foul"}, " Fouls: 0"
            ])
        );
        assert_eq!(
            value(7)["ticker_parts"],
            json!([{"art": "badge"}, " BLU  ", {"art": "icon:corner"}, " Corners: 6"])
        );
        assert_eq!(value(8)["clock"], "FT");
        let mut frame = Canvas::default();
        for i in [0, 1, 2, 3, 5, 6, 7] {
            let cue = &cues[i];
            assert_eq!(
                cue.duration_ms,
                cards::ticker_ms_for_size(value(i), 38, size)
            );
            let scene = cue.scene.prepare(&registry, size)?;
            let mut ink = false;
            for step in 0..=100 {
                scene.render((cue.duration_ms - 1) * step / 100, &mut frame);
                if step == 0 || step == 100 {
                    assert!(frame.rgb.iter().all(|p| *p == [0; 3]));
                } else if i == 6 || i == 7 {
                    ink |= frame.rgb.contains(&[209, 113, 68]);
                } else {
                    ink |= frame.rgb.iter().any(|p| *p != [0; 3]);
                }
            }
            assert!(ink, "missing artwork on {size:?} cue {i}");
        }
    }
    Ok(())
}

#[test]
fn optional_statistics_paginate_and_use_stable_keys_with_localized_labels() -> anyhow::Result<()> {
    let mut registry = Registry::default();
    pixel_football::register(&mut registry)?;
    let mut m = game();
    m.stats[0][0] = "Hoekschoppen".into();
    for i in 0..28 {
        m.stats
            .push([format!("Attempts {i}"), i.to_string(), String::new()]);
        m.stat_keys.push(format!("attempts{i}"));
    }
    let mut options = report((32, 32));
    options.presentation.lettering.report_gap = 80;
    let mut clips = Vec::new();
    options.team_stats(&m, false, &mut clips);
    assert_eq!(clips.len(), 1);
    let parts = &settings(&clips[0])["ticker_parts"];
    assert_eq!(parts[2], json!({"art": "icon:corner"}));
    assert_eq!(parts[3], " Hoekschoppen: 9");
    assert_eq!(
        (parts[4]["gap"].as_u64(), parts[5]["gap"].as_u64()),
        (Some(64), Some(16))
    );
    clips.clear();
    options.presentation.all_stats = true;
    options.presentation.lettering.report_gap = 0;
    options.team_stats(&m, false, &mut clips);
    assert!(clips.len() > 1);
    let mut count = 0;
    for cue in &clips {
        cue.scene.prepare(&registry, (32, 32))?;
        let parts = settings(cue)["ticker_parts"].as_array().unwrap();
        assert_eq!(parts[0], json!({"art": "badge"}));
        assert!(parts.iter().all(|p| p.get("gap").is_none()));
        count += parts
            .iter()
            .filter(|p| p.as_str().is_some_and(|s| s.contains("Attempts")))
            .count();
        assert!(cue.duration_ms > 0);
    }
    assert_eq!(count, 28);
    Ok(())
}

#[test]
fn long_live_report_fits_the_queue_and_scales_the_card_and_banner_together() {
    use pixel_show::playback::{MAX_REPORT_CARDS, MAX_REPORT_MS};
    let mut cue = report((64, 16)).result_line(&game());
    cue.duration_ms = 20000;
    let settings = &mut cue.scene.layers[0].settings;
    settings["duration_ms"] = 20000.into();
    settings["card_ms"] = 8000.into();
    let mut clips = vec![cue; MAX_REPORT_CARDS];
    fit_live_report(&mut clips);
    let total = clips.iter().map(|cue| cue.duration_ms).sum::<u64>();
    assert!(total <= MAX_REPORT_MS && MAX_REPORT_MS - total < MAX_REPORT_CARDS as u64);
    for cue in clips {
        let v = &cue.scene.layers[0].settings;
        assert_eq!(v["duration_ms"], cue.duration_ms);
        assert_eq!(v["card_ms"], cue.duration_ms * 2 / 5);
    }
}
