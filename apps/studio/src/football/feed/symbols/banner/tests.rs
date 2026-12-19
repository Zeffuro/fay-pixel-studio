use super::*;
use pixel_football::archive::Player;

mod panel;

#[test]
fn custom_banners_keep_both_players_once_with_english_and_dutch_fields() {
    let m = Match::default();
    let p = Presentation {
        mode: Mode::Ticker,
        ..Default::default()
    };
    for (key, kind, token) in [
        ("substitution", Kind::Substitution, "{second}"),
        ("substitution", Kind::Substitution, "{speler_uit}"),
        ("foul", Kind::Other, "{fouled}"),
        ("foul", Kind::Other, "{overtreding_op}"),
    ] {
        let event = Event {
            kind,
            code: key.into(),
            player: "Jo".into(),
            second: "Al {score}".into(),
            ..Default::default()
        };
        for message in ["{player}".into(), format!("{{player}} {token}")] {
            let mut styles = Styles::default();
            styles.0.insert(
                key.into(),
                Style {
                    template: message.clone(),
                    ..Default::default()
                },
            );
            for live in [true, false] {
                let clip = p.cue(&styles, &m, &event, [1, 0], 3500, live);
                let v = &clip.scene.layers[0].settings;
                assert_eq!(v["ticker"], "Jo Al {score}");
                let parts = v["ticker_parts"].as_array().unwrap();
                assert_eq!(
                    parts.iter().any(|part| part["gap"] == 5),
                    message == "{player}"
                );
                assert_eq!(
                    v["ticker_parts"].to_string().matches("Al {score}").count(),
                    1
                );
            }
        }
    }
}

#[test]
fn event_typography_and_pace_override_only_the_selected_banner() {
    let m = Match::default();
    let event = Event {
        kind: Kind::Goal,
        player: "Lee".into(),
        ..Default::default()
    };
    let mut p: Presentation =
        ron::from_str("(lettering:(banner_font:hack,banner_size:12))").unwrap();
    p.mode = Mode::Ticker;
    p.panel_banner = true;
    let mut styles = Styles::default();
    styles.0.insert(
        "goal".into(),
        Style {
            template: "{icon} {player}".into(),
            font: Some(Presentation::default().lettering.banner()),
            speed: Some(24),
            hold_ms: Some(4750),
            ..Default::default()
        },
    );
    let mut styles: Styles = ron::from_str(&ron::to_string(&styles).unwrap()).unwrap();
    let mut registry = pixel_core::Registry::default();
    pixel_football::register(&mut registry).unwrap();
    for (live, rate, expected) in [
        (true, 48, 24),
        (false, 38, 24),
        (false, 48, 30),
        (false, 23, 15),
    ] {
        p.speed = rate;
        let clip = p.cue(&styles, &m, &event, [1, 0], 3500, live);
        let settings = &clip.scene.layers[0].settings;
        assert_eq!(settings["banner_font"], "tiny5");
        assert_eq!(settings["banner_size"], 0);
        assert_eq!(settings["panel_banner_speed"], expected);
        let scene = clip.scene.prepare(&registry, (64, 16)).unwrap();
        assert_eq!(scene.native_text().unwrap().speed, expected * 2);
        assert_eq!(Some(clip.duration_ms), scene.suggested_duration_ms());
    }
    let other = Event {
        kind: Kind::Yellow,
        ..Default::default()
    };
    let clip = p.cue(&styles, &m, &other, [1, 0], 3500, true);
    let settings = &clip.scene.layers[0].settings;
    assert_eq!(settings["banner_font"], "hack");
    assert_eq!(settings["banner_size"], 12);
    assert_eq!(settings["panel_banner_speed"], 23);
    styles.0.get_mut("goal").unwrap().motion = Motion::Still;
    assert_eq!(
        p.cue(&styles, &m, &event, [1, 0], 3500, true).duration_ms,
        4750
    );
    assert_eq!(
        p.replay_cue(&styles, &m, &event, [1, 0], 3500).duration_ms,
        4750
    );
    styles.0.get_mut("goal").unwrap().hold_ms = Some(u64::MAX);
    assert_eq!(
        p.cue(&styles, &m, &event, [1, 0], 3500, true).duration_ms,
        10_000
    );
    assert_eq!(
        p.replay_cue(&styles, &m, &event, [1, 0], 3500).duration_ms,
        45_000
    );
}

#[test]
fn event_extra_text_is_literal_and_shared_by_live_and_archived_banners() {
    let m = Match::default();
    let event = Event {
        kind: Kind::Goal,
        score: Some([1, 0]),
        ..Default::default()
    };
    let presentation = Presentation {
        mode: Mode::Ticker,
        ..Default::default()
    };
    let mut styles = Styles::default();
    for template in ["", "{extra}", "{extratekst}"] {
        let extra = "Go! {icon:goal} éééé".to_owned();
        styles.0.insert(
            "goal".into(),
            Style {
                template: template.into(),
                extra: format!("{extra}more"),
                ..Default::default()
            },
        );
        let saved: Styles = ron::from_str(&ron::to_string(&styles).unwrap()).unwrap();
        for live in [true, false] {
            let clip = presentation.cue(&saved, &m, &event, [1, 0], 3500, live);
            let v = &clip.scene.layers[0].settings;
            assert!(v["ticker"].as_str().unwrap().ends_with(&extra));
            if !template.is_empty() {
                assert_eq!(v["ticker_parts"], serde_json::json!([extra]));
            }
        }
    }
}

#[test]
fn banner_motion_is_saved_per_event_and_shared_with_live_and_replay() {
    let m = Match::default();
    let goal = Event {
        kind: Kind::Goal,
        score: Some([1, 0]),
        ..Default::default()
    };
    let p = Presentation {
        mode: Mode::Both,
        ..Default::default()
    };
    let mut styles = Styles::default();
    let old: Style = ron::from_str("(template:\"GOAL\")").unwrap();
    assert_eq!(old.motion, Motion::Always);
    assert!(!old.right);
    for motion in [Motion::Still, Motion::Overflow] {
        let style = Style {
            template: "{badge}".into(),
            motion,
            right: true,
            ..Default::default()
        };
        styles.0.insert("goal".into(), style);
        let saved: Styles = ron::from_str(&ron::to_string(&styles).unwrap()).unwrap();
        assert_eq!(saved, styles);
        for live in [true, false] {
            let cue = p.cue(&saved, &m, &goal, [1, 0], 3500, live);
            assert_eq!(cue.duration_ms, 7000);
            let v = &cue.scene.layers[0].settings;
            assert_eq!(v["card_ms"], 3500);
            assert_eq!(v["banner_right"], true);
            assert_eq!(v["banner_motion"], serde_json::json!(motion));
            let other = Event {
                kind: Kind::Substitution,
                ..Default::default()
            };
            let cue = p.cue(&saved, &m, &other, [1, 0], 3500, live);
            assert!(cue.scene.layers[0].settings.get("banner_motion").is_none());
            assert!(cue.scene.layers[0].settings.get("banner_right").is_none());
        }
    }
}

#[test]
fn square_banner_speed_follows_output_size_and_plain_text_has_no_implicit_art() {
    let m = Match::default();
    let e = Event {
        kind: Kind::Goal,
        ..Default::default()
    };
    let mut p = Presentation {
        mode: Mode::Ticker,
        speed: 12,
        ..Default::default()
    };
    let mut styles = Styles::default();
    let style = Style {
        template: "{badge}{gap:16}{portrait}".into(),
        motion: Motion::Overflow,
        ..Default::default()
    };
    styles.0.insert("goal".into(), style);
    for live in [true, false] {
        p.size = Some((64, 16));
        assert_eq!(p.cue(&styles, &m, &e, [0, 0], 3500, live).duration_ms, 3500);
        p.size = Some((32, 32));
        assert_eq!(p.cue(&styles, &m, &e, [0, 0], 3500, live).duration_ms, 6667);
    }
    let saved: Presentation = ron::from_str(&ron::to_string(&p).unwrap()).unwrap();
    assert!(saved.size.is_none());
    styles.0.get_mut("goal").unwrap().template = "X".into();
    let cue = p.cue(&styles, &m, &e, [0, 0], 3500, true);
    assert_eq!(cue.duration_ms, 3500);
    assert_eq!(
        cue.scene.layers[0].settings["ticker_parts"],
        serde_json::json!(["X"])
    );
}

#[test]
fn goal_example_uses_scoring_club_and_two_ten_pixel_gaps() {
    let mut m = Match::default();
    m.game.away = "Feyenoord".into();
    m.game.away_id = "142".into();
    let e = Event {
        kind: Kind::Goal,
        player: "Sem Steijn".into(),
        away: true,
        score: Some([0, 1]),
        ..Default::default()
    };
    let p = Presentation {
        mode: Mode::Ticker,
        ..Default::default()
    };
    let mut styles = Styles::default();
    for (dutch, label) in [(true, "Doelpuntenmaker"), (false, "Scorer")] {
        styles.0.insert(
            "goal".into(),
            Style {
                template: template::example("goal", dutch),
                ..Default::default()
            },
        );
        for live in [true, false] {
            let cue = p.cue(&styles, &m, &e, [0, 1], 3000, live);
            let v = &cue.scene.layers[0].settings;
            assert_eq!(v["club_id"], "142");
            let parts = v["ticker_parts"].as_array().unwrap();
            assert_eq!(parts[0]["art"], "badge");
            assert_eq!(parts.iter().filter(|part| part["gap"] == 10).count(), 2);
            assert!(parts.iter().any(|part| part["art"] == "portrait"));
            assert!(
                v["ticker"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("{label} Sem Steijn"))
            );
        }
    }
}

#[test]
fn named_icon_uses_its_own_style_on_both_panels() -> anyhow::Result<()> {
    use pixel_core::{Canvas, Registry};
    let mut registry = Registry::default();
    pixel_football::register(&mut registry)?;
    let m = Match::default();
    let e = Event {
        kind: Kind::Goal,
        score: Some([1, 0]),
        ..Default::default()
    };
    let p = Presentation {
        mode: Mode::Ticker,
        ..Default::default()
    };
    let mut styles = Styles::default();
    let color = [9, 221, 77];
    styles.0.insert(
        "free_kick".into(),
        Style {
            icon: Some([127; 7]),
            color: Some(color),
            ..Default::default()
        },
    );
    for template in [
        "{icoon:vrije_trap}{leeg:5}X{leeg:10}",
        "{icon:free_kick}{gap:5}X{gap:10}",
    ] {
        styles.0.insert(
            "goal".into(),
            Style {
                template: template.into(),
                ..Default::default()
            },
        );
        for live in [true, false] {
            let cue = p.cue(&styles, &m, &e, [1, 0], 3000, live);
            let v = &cue.scene.layers[0].settings;
            assert_eq!(
                v["ticker_parts"],
                serde_json::json!([{"art": "icon:free_kick"}, {"gap": 5}, "X", {"gap": 10}])
            );
            for size in [(64, 16), (32, 32)] {
                let ready = cue.scene.prepare(&registry, size)?;
                let mut canvas = Canvas::default();
                let peak = (0..=200)
                    .map(|step| {
                        ready.render(cue.duration_ms * step / 200, &mut canvas);
                        canvas.rgb.iter().filter(|&&rgb| rgb == color).count()
                    })
                    .max();
                assert_eq!(peak, Some(14 * 14), "{size:?}");
            }
        }
    }
    Ok(())
}

#[test]
fn both_modes_skip_inline_photos_by_default_and_allow_repeated_cards() {
    let m = Match::default();
    let e = Event {
        kind: Kind::Penalty,
        score: Some([1, 0]),
        ..Default::default()
    };
    let mut styles = Styles::default();
    styles.0.insert(
        "goal".into(),
        Style {
            template: "{portrait} {player}".into(),
            ..Default::default()
        },
    );
    let mut p: Presentation = ron::from_str("(mode:Both)").unwrap();
    for skip in [true, false] {
        for live in [true, false] {
            let cue = p.cue(&styles, &m, &e, [1, 0], 3500, live);
            let settings = &cue.scene.layers[0].settings;
            assert_eq!(settings["skip_portrait_cards"] == true, skip);
        }
        p.skip_duplicates = false;
    }
}

#[test]
fn scored_penalties_inherit_goals_until_customized_and_awards_remain_separate() {
    let m = Match::default();
    let p = Presentation {
        mode: Mode::Ticker,
        ..Default::default()
    };
    let goal = Event {
        kind: Kind::Penalty,
        score: Some([1, 0]),
        ..Default::default()
    };
    let award = Event {
        code: "penalty-awarded".into(),
        ..Default::default()
    };
    let mut styles = Styles::default();
    let style = |label: &str| Style {
        label: label.into(),
        template: "{event} / {score}".into(),
        ..Default::default()
    };
    styles.0.insert("goal".into(), style("GOL"));
    styles.0.insert("penalty".into(), style("AWARD"));
    for label in ["GOL", "PEN!"] {
        for live in [true, false] {
            let cue = p.cue(&styles, &m, &goal, [1, 0], 3500, live);
            let v = &cue.scene.layers[0].settings;
            assert_eq!(v["cards"][0]["label"], label);
            assert_eq!(v["ticker"], format!("{label} / 1-0"));
            let cue = p.cue(&styles, &m, &award, [0, 0], 3500, live);
            assert_eq!(cue.scene.layers[0].settings["ticker"], "AWARD / 0-0");
        }
        styles.0.insert("scored_penalty".into(), style("PEN!"));
    }
}

#[test]
fn substituted_players_follow_their_roles_and_templates_are_single_pass() {
    let mut m = Match::default();
    m.game.home = "ABC".into();
    m.game.home_score = 5;
    m.players = vec![
        Player {
            id: "i".into(),
            name: "Jo {score}".into(),
            jersey: "8".into(),
            ..Default::default()
        },
        Player {
            id: "o".into(),
            name: "Al".into(),
            jersey: "10".into(),
            ..Default::default()
        },
    ];
    let e = Event {
        kind: Kind::Substitution,
        clock: "32'".into(),
        player_id: "i".into(),
        second_id: "o".into(),
        ..Default::default()
    };
    let p = Presentation {
        mode: Mode::Both,
        speed: 12,
        ..Default::default()
    };
    let mut styles = Styles::default();
    let cue = p.cue(&styles, &m, &e, [1, 0], 9000, true);
    let s = &cue.scene.layers[0].settings;
    assert_eq!(s["ticker"], "32' SUB ABC OUT 10 Al IN 8 Jo {score} 1-0");
    assert_eq!(s["card_ms"], 6000);
    assert_eq!(cue.duration_ms, 10000);
    styles.0.insert(
        "substitution".into(),
        Style {
            template: "{number} {player} for {other_number} {second} {score} {unknown}".into(),
            ..Default::default()
        },
    );
    let cue = p.cue(&styles, &m, &e, [1, 0], 3600, false);
    let s = &cue.scene.layers[0].settings;
    assert_eq!(s["ticker"], "8 Jo {score} for 10 Al 1-0 {unknown}");
    assert_eq!(s["card_ms"], 3600);
    assert_eq!(s["duration_ms"], cue.duration_ms);
    assert!(cue.duration_ms > 10000);
}

#[test]
fn early_events_hide_the_result_and_use_roster_assists() {
    let mut m = Match::default();
    m.game.away_score = 4;
    m.game.away = "XYZ".into();
    let p = Presentation {
        mode: Mode::Ticker,
        ..Default::default()
    };
    let e = Event {
        kind: Kind::Goal,
        clock: "9'".into(),
        away: true,
        player: "Lee".into(),
        assist: "Liu".into(),
        score: Some([0, 1]),
        ..Default::default()
    };
    let s = Styles::default();
    let cue = p.cue(&s, &m, &e, [0, 4], 3000, false);
    assert_eq!(
        cue.scene.layers[0].settings["ticker"],
        "9' GOAL XYZ Lee AST Liu 0-1"
    );
    for message in [
        "{player}",
        "{player} {assist}",
        "{player} {second}",
        "{speler} {speler_uit}",
    ] {
        let mut custom = Styles::default();
        custom.0.insert(
            "goal".into(),
            Style {
                template: message.into(),
                ..Default::default()
            },
        );
        for cue in [
            p.cue(&custom, &m, &e, [0, 4], 3000, true),
            p.replay_cue(&custom, &m, &e, [0, 1], 3000),
        ] {
            let text = cue.scene.layers[0].settings["ticker"].as_str().unwrap();
            assert_eq!(text.matches("Liu").count(), 1, "{message} -> {text}");
        }
    }
    assert_eq!(cue.scene.layers[0].settings["card_ms"], 0);
    let old: Style = ron::from_str("(label:\"GOAL\")").unwrap();
    assert!(old.template.is_empty());
    assert!(
        Presentation::default()
            .cue(&s, &m, &e, [0, 1], 3000, false)
            .scene
            .layers[0]
            .settings
            .get("ticker")
            .is_none()
    );
}

#[test]
fn goal_preview_freezes_matching_scorer_and_rejects_rescinded_goals() {
    use crate::football::feed::{
        Options,
        visuals::{Step, Visual},
    };
    let mut options = Options::default();
    options.visuals.intro = Visual::Snapshot(pixel_core::Scene {
        name: "Goal".into(),
        layers: vec![pixel_core::Layer::new(
            "text",
            serde_json::json!({
                "input": "template",
                "text": "{football.player}|{football.score}|{football.clock}|{football.assist}"
            }),
        )],
    });
    let mut game = live::Fixture {
        id: "42".into(),
        home_score: 1,
        clock: "71'".into(),
        ..Default::default()
    };
    let report = live::Summary {
        game: game.clone(),
        events: vec![Event {
            kind: Kind::Goal,
            player: "Morgan".into(),
            assist: "Taylor".into(),
            clock: "63'".into(),
            score: Some([1, 0]),
            ..Default::default()
        }],
        ..Default::default()
    };
    for (goals, expected) in [
        (1, "Morgan|1-0|63'|Taylor"),
        (0, "|0-0|71'|"),
        (2, "|2-0|71'|"),
    ] {
        game.home_score = goals;
        let cues = options.test_visual(Step::Intro, Some(&game), Some(&report), Some(3), "");
        assert!(cues[0].slot.is_none());
        assert_eq!(cues[0].scene.layers[0].settings["text"], expected);
    }
}

#[test]
fn live_phase_preview_uses_selected_banner_and_respects_custom_art() {
    use crate::football::feed::{
        Options,
        visuals::{Step, Visual},
    };
    let mut o = Options::default();
    o.commentary.presentation.mode = Mode::Ticker;
    let f = live::Fixture {
        home: "A".into(),
        away: "B".into(),
        home_score: 2,
        ..Default::default()
    };
    for (step, expected) in [
        (Step::Kickoff, "KO A 0-0 B"),
        (Step::Half, "HT A 2-0 B"),
        (Step::End, "FT A 2-0 B"),
    ] {
        let cues = o.test_visual(step, Some(&f), None, None, "");
        assert_eq!(cues[0].scene.layers[0].settings["ticker"], expected);
    }
    o.visuals.end = Visual::Panel;
    assert_eq!(
        o.phase(Step::End, &f).scene.layers[0].kind,
        pixel_sources::PANEL_TEXT
    );
}
