use super::*;
use crate::football::archive::store::Store;
use anyhow::Result;
use image::{Rgba, RgbaImage};
use pixel_core::{Canvas, Registry};
use serde_json::{Value, json};

const PANELS: [(u32, u32); 2] = [(64, 16), (32, 32)];

#[test]
fn short_highlight_holds_one_fitted_scorer_for_the_full_incident() -> Result<()> {
    let goal = Event {
        kind: Kind::Goal,
        score: Some([1, 0]),
        player: "Alexandria Vennegoor".into(),
        assist: "Morgan".into(),
        clock: "1'".into(),
        ..Default::default()
    };
    let mut m = Match {
        events: vec![goal],
        ..Default::default()
    };
    m.events.extend((2..=24).map(|_| Event {
        kind: Kind::Yellow,
        ..Default::default()
    }));
    let mut opt = Options::default();
    opt.presentation.lettering =
        serde_json::from_value(json!({"name_style": "full", "player_font": "arcade"}))?;
    let clips = opt.build(&m);
    let cue = &clips[1];
    assert_eq!(cue.duration_ms, 1000);
    assert_eq!(settings(cue)["cards"].as_array().unwrap().len(), 1);
    assert_eq!(settings(cue)["cards"][0]["name"], "Alexandria Vennegoor");
    for size in [(64, 16), (32, 32), (16, 64)] {
        let start = pixels(cue, size, 0)?;
        assert_eq!(start, pixels(cue, size, 999)?);
        assert!(start[start.len() * 3 / 4..].iter().any(|&p| p != [0; 3]));
    }
    opt.mode = Mode::Summary;
    let report = opt.build(&m);
    assert_eq!(settings(&report[1])["cards"][1]["name"], "Morgan");
    assert_eq!(settings(&report[1])["name_style"], "full");
    Ok(())
}

fn fixture() -> Value {
    json!({"header": {"id": "3", "competitions": [{
        "date": "2026-12-16T17:45Z",
        "status": {"type": {"name": "STATUS_FULL_TIME", "state": "post", "completed": true}},
        "competitors": [
            {"homeAway": "home", "team": {"id": "142", "displayName": "Thuis"}, "score": "0"},
            {"homeAway": "away", "team": {"id": "2", "displayName": "Uit"}, "score": "1"}
        ]
    }]}})
}

fn settings(cue: &Interrupt) -> &Value {
    &cue.scene.layers[0].settings
}

fn portrait([r, g, b]: [u8; 3]) -> String {
    cards::encode(&RgbaImage::from_pixel(16, 16, Rgba([r, g, b, 255]))).unwrap()
}

fn pixels(cue: &Interrupt, size: (u32, u32), at: u64) -> Result<Vec<[u8; 3]>> {
    let mut registry = Registry::default();
    pixel_football::register(&mut registry)?;
    let mut canvas = Canvas::default();
    cue.scene.prepare(&registry, size)?.render(at, &mut canvas);
    Ok(canvas.rgb)
}

#[test]
fn archived_scorer_survives_a_stale_live_update_and_respects_event_selection() -> Result<()> {
    let mut data = fixture();
    let scorer = json!({"id": "45", "displayName": "Speler"});
    data["rosters"] =
        json!([{"team": {"id": "2"}, "roster": [{"jersey": "10", "athlete": scorer}]}]);
    data["keyEvents"] = json!([{"id": "11", "type": {"type": "goal"}, "clock": {"displayValue": "13'"},
        "period": {"number": 1}, "team": {"id": "2"}, "text": "Goal! Thuis 0, Uit 1.",
        "participants": [{"athlete": scorer}]}]);
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("archive.db");
    let mut db = Store::open(&path)?;
    db.put("ned.1", data, None)?;
    let mut stale = fixture();
    stale["header"]["competitions"][0]["status"]["type"] =
        json!({"name": "STATUS_IN_PROGRESS", "state": "in", "completed": false});
    db.put("ned.1", stale, None)?;
    drop(db);
    let m = Store::open(&path)?.load("3")?;
    assert!(m.game.finished);
    assert_eq!(m.game.away_id, "2");
    let mut options = Options {
        mode: Mode::Events,
        hidden: ["goal", "final"].into(),
        presentation: ron::from_str("(mode:Both)")?,
        ..Default::default()
    };
    assert!(options.build(&m).is_empty());
    options.hidden.remove("goal");
    for mode in [Mode::Events, Mode::Summary] {
        options.mode = mode;
        let cues = options.build(&m);
        assert_eq!(cues.len(), if mode == Mode::Events { 3 } else { 4 });
        let goal = settings(&cues[1]);
        assert_eq!(goal["cards"][0]["number"], "10");
        assert_eq!(goal["cards"][0]["name"], "Speler");
        assert!(goal["ticker"].as_str().unwrap().ends_with("10 Speler 0-1"));
        assert_eq!(settings(&cues[2])["away_score"], 1);
        assert_eq!(settings(&cues[2])["clock"], "13'");
        for size in PANELS {
            let card = pixels(&cues[1], size, 0)?;
            let banner = pixels(&cues[1], size, goal["card_ms"].as_u64().unwrap() + 1000)?;
            assert_ne!(card, banner);
            assert!(banner.iter().any(|&p| p != [0; 3]));
        }
    }
    Ok(())
}

#[test]
fn lineup_and_report_show_the_same_starting_xi_with_portrait_and_no_reserves() -> Result<()> {
    let mut data = fixture();
    data["rosters"] = json!([{"team": {"id": "142"}, "formation": "4-3-3", "roster": [
        {"athlete": {"id": "975000110", "displayName": "Basis"}, "starter": true, "jersey": "7"},
        {"athlete": {"id": "975000111", "displayName": "Reserve"}, "starter": false, "jersey": "18"}
    ]}]);
    let m = pixel_football::archive::parse("ned.1", &data)?;
    let color = [41, 157, 31];
    let mut options = Options {
        mode: Mode::Lineups,
        ..Default::default()
    };
    let (lineup, report) = art::with_portrait(975000110, portrait(color), || {
        let lineup = options.build(&m);
        options.mode = Mode::Summary;
        (lineup, options.build(&m))
    });
    assert_eq!(lineup.len(), 2);
    assert_eq!(report.len(), 4);
    for i in 0..2 {
        assert_eq!(lineup[i].scene, report[i + 1].scene);
    }
    assert_eq!(settings(&lineup[0])["cards"][0]["name"], "4-3-3");
    let starter = &settings(&lineup[1])["cards"][0];
    assert_eq!(starter["name"], "Basis");
    assert_eq!(starter["number"], "7");
    assert_eq!(starter["label"], "XI");
    for size in PANELS {
        assert!(pixels(&lineup[1], size, 0)?.contains(&color));
    }
    options.mode = Mode::Lineups;
    options.away = Some(true);
    assert!(options.build(&m).is_empty());
    Ok(())
}

#[test]
fn two_player_foul_keeps_both_portraits_and_slows_cards_and_banner_together() -> Result<()> {
    let mut data = fixture();
    let first = json!({"id": "975000120", "displayName": "Eerste Speler"});
    let second = json!({"id": "975000121", "displayName": "Tweede Speler"});
    data["rosters"] = json!([{"team": {"id": "142"}, "roster": [
        {"athlete": first, "jersey": "7"}, {"athlete": second, "jersey": "9"}
    ]}]);
    data["keyEvents"] = json!([
        {
            "id": "4",
            "type": {"type": "foul"},
            "clock": {"displayValue": "24'"},
            "text": "Foul by Eerste Speler. Tweede Speler wins a free kick.",
            "participants": [{"athlete": first}]
        }
    ]);
    let m = pixel_football::archive::parse("ned.1", &data)?;
    let colors = [[55, 23, 81], [190, 127, 13]];
    let mut options = Options {
        mode: Mode::Events,
        presentation: ron::from_str("(mode:Both)")?,
        ..Default::default()
    };
    let [slow, fast] = art::with_portrait(975000120, portrait(colors[0]), || {
        art::with_portrait(975000121, portrait(colors[1]), || {
            [60, 140].map(|speed| {
                options.speed = speed;
                options.build(&m).remove(1)
            })
        })
    });
    let cards_ms = |cue: &Interrupt| settings(cue)["card_ms"].as_u64().unwrap();
    assert!(cards_ms(&slow) > cards_ms(&fast));
    assert!(slow.duration_ms - cards_ms(&slow) > fast.duration_ms - cards_ms(&fast));
    for cue in [slow, fast] {
        let v = settings(&cue);
        assert!(
            v["ticker"]
                .as_str()
                .unwrap()
                .contains("7 Eerste Speler vs 9 Tweede Speler")
        );
        for (i, (number, name)) in [("7", "Eerste Speler"), ("9", "Tweede Speler")]
            .into_iter()
            .enumerate()
        {
            let card = &v["cards"][i];
            assert_eq!(card["clock"], "24'");
            assert_eq!(card["number"], number);
            assert_eq!(card["name"], name);
            for size in PANELS {
                let frame = pixels(&cue, size, cards_ms(&cue) * (1 + 2 * i as u64) / 4)?;
                assert!(frame.contains(&colors[i]));
                assert!(!frame.contains(&colors[1 - i]));
            }
        }
    }
    Ok(())
}

#[test]
fn both_scorers_keep_their_historical_banner_but_only_the_followed_club_gets_media() -> Result<()> {
    let mut data = fixture();
    data["header"]["competitions"][0]["competitors"][0]["score"] = "1".into();
    data["keyEvents"] = json!([
        {
            "id": "4",
            "type": {"type": "goal"},
            "clock": {"displayValue": "7'"},
            "team": {"id": "2"},
            "text": "Goal! Thuis 0, Uit 1.",
            "participants": [{"athlete": {"id": "5", "displayName": "Uitspeler"}}]
        },
        {
            "id": "7",
            "type": {"type": "goal"},
            "clock": {"displayValue": "24'"},
            "team": {"id": "142"},
            "text": "Goal! Thuis 1, Uit 1.",
            "participants": [{"athlete": {"id": "6", "displayName": "Thuisspeler"}}]
        }
    ]);
    let m = pixel_football::archive::parse("ned.1", &data)?;
    let mut live = feed::Options::default();
    live.target = Some(feed::Target::main_club());
    live.club_only = true;
    live.visuals.intro = feed::visuals::Visual::Image("goal.gif".into());
    let mut options = Options {
        mode: Mode::Events,
        hidden: ["final"].into(),
        presentation: ron::from_str("(mode:Both)")?,
        symbols: serde_json::from_value(
            json!({"goal": {"template": "{clubnaam} · {scorethuis}-{scoreuit}"}}),
        )?,
        ..Default::default()
    };
    let clips = options.styled(&m, Some(&live)).unwrap();
    assert_eq!(clips.len(), 6);
    assert_eq!(
        clips[3].scene,
        live.visuals
            .event(feed::visuals::Step::Intro, &m.game, None)
            .scene
    );
    for (i, name, caption, home, clock) in [
        (1, "Uitspeler", "UIT · 0-1", 0, "7'"),
        (4, "Thuisspeler", "THU · 1-1", 1, "24'"),
    ] {
        let event = settings(&clips[i]);
        assert_eq!(event["cards"][0]["name"], name);
        assert_eq!(event["ticker"], caption);
        let board = settings(&clips[i + 1]);
        assert_eq!(board["home_score"], home);
        assert_eq!(board["away_score"], 1);
        assert_eq!(board["clock"], clock);
        for size in PANELS {
            assert_ne!(pixels(&clips[i], size, 0)?, pixels(&clips[i + 1], size, 0)?);
        }
    }
    options.mode = Mode::Summary;
    let report = options.build(&m);
    assert_eq!(settings(&report[1])["cards"][0]["name"], "Uitspeler");
    Ok(())
}
