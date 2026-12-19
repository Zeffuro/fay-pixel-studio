use pixel_core::{Control, Registry, Source};
use pixel_football::{EN, NL, register};
use serde_json::{Value, json};

fn registry() -> Registry {
    let mut registry = Registry::default();
    register(&mut registry).unwrap();
    registry
}

fn frame(source: &dyn Source, ms: u64) -> Vec<[u8; 4]> {
    let mut pixels = vec![[0; 4]; 1024];
    source.paint(ms, &mut pixels);
    pixels
}

#[test]
fn replay_fields_and_choices_have_defaults_and_both_translations() {
    let registry = registry();
    let replay = registry.get("football.replay").unwrap();
    let localized = |id: &str| {
        let key = format!("{id} = ");
        let catalogs = if id.starts_with("sources-font-") {
            [pixel_sources::EN, pixel_sources::NL]
        } else {
            [EN, NL]
        };
        for catalog in catalogs {
            assert!(
                catalog.lines().any(|line| line
                    .strip_prefix(&key)
                    .is_some_and(|s| !s.trim().is_empty())),
                "{id}"
            );
        }
    };
    localized(replay.title);
    for field in &replay.fields {
        localized(field.title);
        assert!(replay.defaults.get(field.key).is_some());
        if let Control::Choice(choices) = field.kind {
            assert!(
                choices
                    .iter()
                    .any(|(id, _)| replay.defaults[field.key] == *id)
            );
            for (_, title) in choices {
                localized(title);
            }
        }
    }
}

#[test]
fn one_banner_per_goal_then_manual_score_frames_then_black() {
    let registry = registry();
    let replay = registry.get("football.replay").unwrap();
    let scoreboard = registry.get("football.scoreboard").unwrap();
    let settings = json!({
        "events": "24 H penalty-scored R. Jansen; 24 H goal R. Jansen 1-0; 90+2 A goal Lee 1-1",
        "home": "RED", "away": "BLU", "extra_color": [52, 22, 56], "speed": "normal"
    });
    for size in [(64, 16), (16, 64), (32, 32)] {
        let source = (replay.prepare)(&settings, size).unwrap();
        let dwell = 2237;
        assert!(source.animated());
        assert!(!source.requires_live_input());
        assert_eq!(source.duration_ms(), Some(4 * dwell + 420));
        let paint = |ms| frame(&*source, ms);
        let black = vec![[0, 0, 0, 255]; 1024];
        assert_ne!(paint(0), black);
        assert_eq!(paint(0), paint(dwell - 1));
        assert_ne!(paint(0), paint(2 * dwell));
        for (step, clock, away) in [(1, "24", 0), (3, "90+2", 1)] {
            let mut board = settings.clone();
            board["clock"] = json!(clock);
            board["home_score"] = json!(1);
            board["away_score"] = json!(away);
            let manual = (scoreboard.prepare)(&board, size).unwrap();
            assert_eq!(paint(step * dwell), frame(&*manual, 0));
        }
        assert_ne!(paint(4 * dwell - 1), black);
        assert_eq!(paint(4 * dwell), black);
        assert_eq!(paint(u64::MAX), black);
    }
}

#[test]
fn styled_replay_matches_manual_boards_when_seeking_and_reuses_one_frame() {
    let registry = registry();
    let replay = registry.get("football.replay").unwrap();
    let scoreboard = registry.get("football.scoreboard").unwrap();
    let mut settings = json!({"events": "3 H goal Sky; 90+4 A goal Kim"});
    let size = (64, 16);
    let plain = (replay.prepare)(&settings, size).unwrap();
    settings["score_font"] = json!("tiny");
    settings["clock_font"] = json!("medium");
    settings["score_size"] = json!(5);
    settings["clock_size"] = json!(6);
    let styled = (replay.prepare)(&settings, size).unwrap();
    let bytes = plain.retained_bytes() + 1024 * 4;
    assert_eq!(styled.retained_bytes(), bytes);
    assert_eq!(frame(&*styled, 0), frame(&*plain, 0));
    settings["home_score"] = json!(1);
    for (step, clock, away) in [(1, "3", 0), (3, "90+4", 1), (1, "3", 0)] {
        settings["clock"] = json!(clock);
        settings["away_score"] = json!(away);
        let manual = (scoreboard.prepare)(&settings, size).unwrap();
        let ms = step * 1771;
        let expected = frame(&*manual, 0);
        assert_ne!(expected, frame(&*plain, ms));
        assert_eq!(expected, frame(&*styled, ms));
        assert_eq!(expected, frame(&*styled, ms + 1770));
        assert_eq!(styled.retained_bytes(), bytes);
    }
}

#[test]
fn var_banner_without_cancelled_goal_and_optional_repeat() {
    let registry = registry();
    let replay = registry.get("football.replay").unwrap();
    for (speed, dwell) in [("slow", 3696), ("normal", 2237), ("fast", 1771)] {
        let mut settings = json!({
            "events": "24 H deleted-after-review Sky 0-0; 24 H var Sky; 37 H own-goal Sky 1-0",
            "speed": speed, "repeat": true
        });
        let source = (replay.prepare)(&settings, (64, 16)).unwrap();
        let duration = 3 * dwell + 420;
        assert_eq!(source.duration_ms(), Some(duration));
        assert_ne!(frame(&*source, 0), frame(&*source, dwell));
        assert_eq!(frame(&*source, duration - 1), vec![[0, 0, 0, 255]; 1024]);
        assert_eq!(frame(&*source, duration), frame(&*source, 0));
        settings["show_var"] = Value::Bool(false);
        let goals = (replay.prepare)(&settings, (64, 16)).unwrap();
        assert_eq!(goals.duration_ms(), Some(2 * dwell + 420));
        assert_eq!(frame(&*goals, 0), frame(&*source, dwell));
        assert_eq!(frame(&*goals, dwell), frame(&*source, 2 * dwell));
    }
}

#[test]
fn default_replay_fits_an_eight_second_scene_and_storage_is_bounded() {
    let registry = registry();
    let replay = registry.get("football.replay").unwrap();
    let source = (replay.prepare)(&replay.defaults, (64, 16)).unwrap();
    assert_eq!(source.duration_ms(), Some(7504));
    let large = (replay.prepare)(&replay.defaults, (1024, 1024)).unwrap();
    assert_eq!(source.retained_bytes(), large.retained_bytes());
    assert!(source.retained_bytes() > 0);
    assert!((replay.prepare)(&replay.defaults, (0, 16)).is_err());
    assert!((replay.prepare)(&json!({"events": []}), (64, 16)).is_err());
}

#[test]
fn no_goal_banner_is_editable_and_never_awards_a_score() {
    let registry = registry();
    let replay = registry.get("football.replay").unwrap();
    let mut settings = json!({"events": "21 H goal Lee; 21 H var-no-goal Lee"});
    let prepare = |settings: &Value| (replay.prepare)(settings, (64, 16)).unwrap();
    let original = prepare(&settings);
    assert_eq!(original.duration_ms(), Some(1771 + 420));
    settings["no_goal_label"] = json!("AFGEKEURD");
    assert_ne!(frame(&*original, 0), frame(&*prepare(&settings), 0));
    settings["show_var"] = Value::Bool(false);
    let hidden = prepare(&settings);
    assert_eq!(hidden.duration_ms(), Some(420));
    assert_eq!(frame(&*hidden, 0), vec![[0, 0, 0, 255]; 1024]);
}

#[test]
fn latest_goal_uses_final_decisions_and_the_actual_replay_clock() {
    use pixel_football::Replay;
    let settings = json!({
        "events": "3 H goal Sami; 4 A var; 5 A penalty-scored Lee; 5 A goal Lee 1-1; 6 H goal Rae; 6 H var-no-goal Rae; 7 A var",
        "speed": "slow"
    });
    let replay = Replay::new(&settings, (64, 16)).unwrap();
    let dwell = 3696;
    assert_eq!(replay.score(), [1, 1]);
    assert_eq!(replay.playable_ms(), Some(7 * dwell + 420));
    assert_eq!(replay.last_goal(), Some(3 * dwell..5 * dwell));
    let goal = Replay::new(
        &json!({"events": "5 A goal Lee 1-1", "speed": "slow"}),
        (64, 16),
    )
    .unwrap();
    for ms in [0, dwell, 2 * dwell - 1] {
        assert_eq!(frame(&replay, 3 * dwell + ms), frame(&goal, ms));
    }
    let mut settings = settings;
    settings["show_var"] = json!(false);
    let hidden = Replay::new(&settings, (64, 16)).unwrap();
    assert_eq!(hidden.last_goal(), Some(2 * dwell..4 * dwell));
    settings["events"] = json!("2 H goal Max; 2 H var-no-goal Max");
    let empty = Replay::new(&settings, (64, 16)).unwrap();
    assert_eq!(empty.last_goal(), None);
    assert_eq!(empty.score(), [0, 0]);
    assert_eq!(empty.playable_ms(), None);
}
