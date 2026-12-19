use super::*;
use pixel_core::{Canvas, Registry};
use pixel_football::archive::PeriodTiming;

fn rendered(cue: &Interrupt, size: (u32, u32)) -> Vec<[u8; 3]> {
    let mut registry = Registry::default();
    pixel_football::register(&mut registry).unwrap();
    let source = cue.scene.prepare(&registry, size).unwrap();
    let mut canvas = Canvas::default();
    source.render(cue.duration_ms / 2, &mut canvas);
    canvas.rgb
}

#[test]
fn replay_tempo_gives_each_participant_and_the_score_a_full_hold() {
    let m = Match {
        events: vec![
            Event {
                kind: Kind::Substitution,
                player: "Jo".into(),
                second: "Al".into(),
                ..Default::default()
            },
            Event {
                kind: Kind::Goal,
                player: "Jo".into(),
                score: Some([1, 0]),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    for (rate, dwell) in [(12, 5000), (23, 3696), (38, 2237), (48, 1771), (100, 1250)] {
        let mut opt = Options {
            mode: Mode::Events,
            presentation: ron::from_str(&format!("(mode:Both,speed:{rate})")).unwrap(),
            ..Default::default()
        };
        let cues = opt.build(&m);
        assert_eq!(cues[1].scene.layers[0].settings["card_ms"], 2 * dwell);
        assert_eq!(cues[2].scene.layers[0].settings["card_ms"], dwell);
        assert_eq!(cues[3].duration_ms, dwell);
        assert!(cues[1].duration_ms > 2 * dwell);
        assert_eq!(
            cues[1].scene.layers[0].settings["duration_ms"],
            cues[1].duration_ms
        );
        opt.mode = Mode::One;
        opt.speed = 200;
        let single = opt.build(&m);
        assert_eq!(single[0].scene.layers[0].settings["card_ms"], dwell);
        assert_eq!(single[0].duration_ms, cues[1].duration_ms / 2);
    }
}

#[test]
fn report_opens_with_the_result_while_chronological_replay_starts_at_kickoff() {
    let mut m = Match::default();
    m.game.finished = true;
    m.game.home_score = 3;
    m.game.away_score = 2;
    m.events.push(Event {
        kind: Kind::Goal,
        player: "Sam".into(),
        score: Some([1, 0]),
        ..Default::default()
    });
    for (mode, home, away, clock) in [(Mode::Summary, 3, 2, "FT"), (Mode::Events, 0, 0, "0'")] {
        let clips = Options {
            mode,
            ..Default::default()
        }
        .build(&m);
        let settings = &clips[0].scene.layers[0].settings;
        assert_eq!(settings["home_score"], home);
        assert_eq!(settings["away_score"], away);
        assert_eq!(settings["clock"], clock);
    }
}

#[test]
fn lineup_selection_is_local_and_full_reports_open_with_both_formations() {
    let m = Match {
        formations: ["4-4-2".into(), "4-3-3".into()],
        players: vec![
            Player {
                starter: true,
                name: "Jan".into(),
                ..Default::default()
            },
            Player {
                starter: true,
                away: true,
                name: "Leo".into(),
                ..Default::default()
            },
            Player {
                starter: false,
                away: true,
                name: "Ben".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let mut opt = Options {
        mode: Mode::Lineups,
        ..Default::default()
    };
    let names = |options: &Options| {
        options
            .build(&m)
            .into_iter()
            .filter_map(|clip| {
                clip.scene.layers[0].settings["cards"][0]["name"]
                    .as_str()
                    .map(str::to_owned)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&opt), ["4-4-2", "4-3-3", "Jan", "Leo"]);
    opt.roster = Roster::Formations;
    assert_eq!(names(&opt), ["4-4-2", "4-3-3"]);
    opt.away = Some(false);
    assert_eq!(names(&opt), ["4-4-2"]);
    opt.away = Some(true);
    opt.roster = Roster::Complete;
    assert_eq!(names(&opt), ["4-3-3", "Leo"]);
    opt.roster = Roster::Starters;
    assert_eq!(names(&opt), ["Leo"]);
    opt.mode = Mode::Summary;
    assert_eq!(names(&opt), ["4-4-2", "4-3-3", "Jan", "Leo"]);
}

#[test]
fn roster_and_info_cards_keep_the_same_style_with_match_alerts_off() {
    let m = Match {
        formations: ["4-3-3".into(), String::new()],
        players: vec![Player {
            starter: true,
            name: "Eli de Wit".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut opt = Options {
        mode: Mode::Lineups,
        ..Default::default()
    };
    opt.presentation.lettering = serde_json::from_value(serde_json::json!({
        "player_font": "medium", "name_color": [24, 192, 60], "name_style": "surname"
    }))
    .unwrap();
    let clips = opt.build(&m);
    assert_eq!(clips.len(), 2);
    for clip in clips {
        assert_eq!(clip.scene.layers[0].settings["player_font"], "medium");
        assert_eq!(clip.scene.layers[0].settings["name_style"], "surname");
        assert!(rendered(&clip, (64, 16)).contains(&[24, 192, 60]));
    }
}

#[test]
fn report_places_known_period_times_before_stats_and_keeps_each_value_distinct() {
    let m = Match {
        timing: [
            PeriodTiming {
                end_clock: "45+4'".into(),
                announced_minutes: Some(3),
            },
            PeriodTiming {
                end_clock: "90+7'".into(),
                announced_minutes: None,
            },
            PeriodTiming {
                end_clock: String::new(),
                announced_minutes: Some(0),
            },
            PeriodTiming::default(),
        ],
        stats: vec![["Shots".into(), "8".into(), "4".into()]],
        ..Default::default()
    };
    let options = Options {
        mode: Mode::Summary,
        speed: 200,
        ..Default::default()
    };
    let cues = options.build(&m);
    assert_eq!(cues.len(), 6);
    assert!(cues[4].scene.name.contains("Shots"));
    for (cue, (title, body)) in
        cues[1..4]
            .iter()
            .zip([("1H +3m", "45+4'"), ("2H", "90+7'"), ("ET1", "+0 min")])
    {
        let settings = &cue.scene.layers[0].settings;
        assert_eq!(settings["cards"][0]["label"], title);
        assert_eq!(settings["cards"][0]["name"], body);
        assert_eq!(settings["duration_ms"], 1600);
        assert_eq!(cue.duration_ms, 1600);
    }
    let mut changed = m.clone();
    changed.timing[0].announced_minutes = Some(8);
    let allowance = options.build(&changed);
    changed.timing[0].end_clock = "45+9'".into();
    let whistle = options.build(&changed);
    for size in [(64, 16), (32, 32)] {
        let original = rendered(&cues[1], size);
        let other_allowance = rendered(&allowance[1], size);
        let other_clock = rendered(&whistle[1], size);
        assert_ne!(original, other_allowance);
        assert_ne!(other_allowance, other_clock);
    }
    assert_eq!(Options::default().build(&m).len(), 1);
}

#[test]
fn replay_shares_the_live_announcement_and_keeps_clock_only_fallbacks_honest() {
    let mut m = Match {
        events: vec![Event {
            code: "added-time".into(),
            clock: "90+1'".into(),
            label: "Added time".into(),
            detail: "Fourth official has announced 4 minutes of added time.".into(),
            period: 2,
            ..Default::default()
        }],
        ..Default::default()
    };
    let opt = Options {
        mode: Mode::One,
        ..Default::default()
    };
    let cues = opt.build(&m);
    let card = &cues[0].scene.layers[0].settings["cards"][0];
    assert_eq!(card["name"], "+4 min");
    assert_eq!(card["clock"], "90+1'");
    assert_eq!(card["role"], "added_time");
    assert_eq!(event_text(&m.events[0]), "Added time  +4 min");
    let live = cards::event(&m, &m.events[0], cues[0].duration_ms);
    assert_eq!(live.layers[0].settings["cards"][0], *card);
    m.events[0].detail.clear();
    let fallback = opt.build(&m);
    let card = &fallback[0].scene.layers[0].settings["cards"][0];
    assert_eq!(card["name"], "90+1'");
    assert_eq!(card["clock"], "");
    for size in [(64, 16), (32, 32)] {
        assert_ne!(rendered(&cues[0], size), rendered(&fallback[0], size));
    }
}
