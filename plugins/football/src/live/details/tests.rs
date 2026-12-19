use super::*;
use crate::{
    archive::Kind,
    live::{Tracker, category},
};
use serde_json::json;

const HOME: MatchEvent = MatchEvent::Goal { home: true };
const AWAY: MatchEvent = MatchEvent::Goal { home: false };

mod corrections;

#[test]
fn commentary_merges_with_key_events_and_emits_only_new_incidents_once() {
    let now = Instant::now();
    let mut game = game();
    let mut track = DetailTracker::default();
    let mut data = payload(0, 0);
    let incident = |id: u8, code: &str, text: &str| {
        json!({
            "id": id.to_string(), "type": {"type": code, "text": code}, "text": text,
            "period": {"number": 2}, "clock": {"displayValue": "90'+2'"}
        })
    };
    let mut initial = incident(1, "corner-awarded", "Corner, Feyenoord.");
    initial["clock"]["displayValue"] = json!("23'");
    data["keyEvents"] = json!([initial]);
    let baseline = parse(&game, &data).unwrap();
    assert_eq!(category(&baseline.events[0]), "corner");
    assert!(track.observe(&game, &[], Some(&baseline), now).is_empty());
    game.clock = "90+2'".into();
    let red = incident(2, "red-card", "A player is shown the red card.");
    data["keyEvents"] = json!([initial, red]);
    data["commentary"] = json!([
        {"play": red},
        {"play": incident(3, "penalty---missed", "Penalty saved.")},
        {"play": incident(4, "corner-awarded", "Corner, Feyenoord.")},
        {
            "sequence": 12,
            "time": {"displayValue": "90'"},
            "text": "Fourth official has announced 4 minutes of added time."
        }
    ]);
    let fresh = parse(&game, &data).unwrap();
    let notices = track.observe(&game, &[], Some(&fresh), now);
    assert_eq!(tags(&notices), ["added_time", "red", "miss", "corner"]);
    assert_eq!(
        notices[0].detail.as_ref().unwrap().announced_minutes(),
        Some(4)
    );
    game.clock = "90+3'".into();
    assert!(
        track
            .observe(&game, &[], Some(&parse(&game, &data).unwrap()), now)
            .is_empty()
    );
}

#[test]
fn early_booking_waits_for_confirmed_kickoff_and_appears_once() {
    let mut tracker = DetailTracker::default();
    let now = Instant::now();
    let mut fixture = game();
    fixture.live = false;
    let mut data = Summary {
        game: fixture.clone(),
        ..Default::default()
    };
    tracker.observe(&fixture, &[], Some(&data), now);
    data.game.live = true;
    data.events.push(Event {
        kind: Kind::Yellow,
        player: "Alex".into(),
        ..Default::default()
    });
    assert!(tracker.observe(&fixture, &[], Some(&data), now).is_empty());
    fixture.live = true;
    let notices = tracker.observe(&fixture, &[MatchEvent::Kickoff], Some(&data), now);
    assert_eq!(notices.len(), 2);
    assert_eq!(notices[1].event, MatchEvent::Detail);
    assert!(tracker.observe(&fixture, &[], Some(&data), now).is_empty());
}

#[test]
fn muted_pending_goal_and_final_survive_as_history_only() {
    let mut tracker = DetailTracker::default();
    let now = Instant::now();
    let mut fixture = game();
    tracker.observe(&fixture, &[], None, now);
    fixture.home_score = 1;
    fixture.finished = true;
    fixture.live = false;
    assert!(
        tracker
            .observe(&fixture, &[HOME, MatchEvent::Final], None, now)
            .is_empty()
    );
    tracker.suppress_pending();
    let notices = tracker.observe(&fixture, &[], None, now + Duration::from_secs(60));
    assert_eq!(notices.len(), 2);
    assert!(notices.iter().all(|n| n.suppressed));
    assert_eq!(notices[1].event, MatchEvent::Final);
}

fn game() -> Fixture {
    Fixture {
        id: "123".into(),
        league: "all".into(),
        home_id: "10".into(),
        away_id: "20".into(),
        live: true,
        clock: "71'".into(),
        ..Default::default()
    }
}

fn payload(home: u8, away: u8) -> Value {
    json!({"header": {"id": "123", "competitions": [{
        "date": "2026-12-16T17:45Z",
        "status": {"period": 2, "type": {"name": "STATUS_IN_PROGRESS", "state": "in"}},
        "competitors": [
            {"homeAway": "away", "team": {"id": "20", "shortDisplayName": "Away"}, "score": away},
            {"homeAway": "home", "team": {"id": 10, "displayName": "Home"}, "score": home}
        ]
    }]}, "rosters": [{"team": {"id": 20}, "formation": "4-3-3", "roster": [
        {"starter": true, "athlete": {"displayName": "Bo", "id": 9}, "jersey": "8"},
        {"athlete": {"displayName": "Jen", "id": 7}, "jersey": "10"}
    ]}]})
}

fn goals() -> Value {
    let mut data = payload(2, 1);
    data["keyEvents"] = json!([
        {"id": "g1", "type": {"type": "penalty---scored"}, "clock": {"displayValue": "4'"},
         "participants": [{"athlete": {"id": 9}}], "team": {"id": 20}},
        {"id": "g1b", "type": {"type": "goal"}, "clock": {"displayValue": "4'"},
         "text": "Goal! Home 0, Away 1. Bo (Away) scores.", "team": {"id": 20}},
        {"id": "g2", "type": {"type": "own-goal"}, "clock": {"displayValue": "50'"},
         "participants": [{"athlete": {"id": 9}}], "team": {"id": 20}},
        {"id": "g3", "type": {"type": "goal"}, "clock": {"displayValue": "69'"},
         "text": "Goal! Home 2, Away 1. Ash (Home) scores."}
    ]);
    data
}

fn tags(rows: &[Notice]) -> Vec<&'static str> {
    rows.iter()
        .map(|n| category(n.detail.as_ref().unwrap()))
        .collect()
}

#[test]
fn one_response_links_starters_players_and_events_and_rejects_mismatches() {
    let game = game();
    let mut data = goals();
    data["header"]["league"] = json!({"slug": "ned.1"});
    let details = parse(&game, &data).unwrap();
    assert_eq!(details.game.league, "all");
    let starter = &details.lineups[1].starters[0];
    assert_eq!(starter.id, "9");
    assert_eq!(details.players[0].id, starter.id);
    assert_eq!(details.players[0].jersey, starter.number);
    assert_eq!(details.events.len(), 3);
    assert_eq!(details.events[0].kind, Kind::Penalty);
    assert_eq!(details.events[1].kind, Kind::OwnGoal);
    assert_eq!(details.events[1].player_id, starter.id);
    assert!(!details.events[1].away);
    data["header"]["competitions"][0]["competitors"][0]["team"]["id"] = json!(30);
    assert!(parse(&game, &data).is_err());
    data["header"]["id"] = json!(124);
    assert!(parse(&game, &data).is_err());
    assert!(
        summary(&Fixture {
            id: "../".into(),
            ..game
        })
        .is_err()
    );
}

#[test]
fn awaiting_first_summary_preserves_scoreboard_changes_without_replaying_earlier_goals_or_cards() {
    let now = Instant::now();
    let mut track = DetailTracker::default();
    let mut board = Tracker::default();
    let mut game = game();
    game.away_score = 1;
    assert!(
        track
            .observe(&game, &board.observe(&game), None, now)
            .is_empty()
    );
    game.home_score = 2;
    assert!(
        track
            .observe(&game, &board.observe(&game), None, now)
            .is_empty()
    );
    let mut data = goals();
    data["commentary"] =
        json!([{"text": "Bo (Away) is shown the yellow card.", "time": {"displayValue": "8'"}}]);
    let summary = parse(&game, &data).unwrap();
    let got = track.observe(&game, &[], Some(&summary), now);
    assert_eq!(
        got.iter()
            .map(|n| (n.event, score(&n.game), n.game.clock.as_str()))
            .collect::<Vec<_>>(),
        [(HOME, [1, 1], "50'"), (HOME, [2, 1], "69'")]
    );
    assert_eq!(got[0].detail.as_ref().unwrap().player, "Bo");
    assert_eq!(got[1].detail.as_ref().unwrap().player, "Ash");
    assert!(track.observe(&game, &[], Some(&summary), now).is_empty());
    assert_eq!(track.deadline(), None);
}

#[test]
fn summary_ahead_of_the_board_waits_for_confirmation_then_orders_both_sides() {
    let now = Instant::now();
    let mut track = DetailTracker::default();
    let mut game = game();
    let summary = parse(&game, &goals()).unwrap();
    assert!(track.observe(&game, &[], Some(&summary), now).is_empty());
    game.away_score = 1;
    game.home_score = 2;
    let got = track.observe(&game, &[HOME, AWAY], None, now);
    assert_eq!(
        got.iter()
            .map(|n| (n.event, score(&n.game)))
            .collect::<Vec<_>>(),
        [(AWAY, [0, 1]), (HOME, [1, 1]), (HOME, [2, 1])]
    );
    assert!(
        track
            .observe(&game, &[HOME, AWAY], Some(&summary), now)
            .is_empty()
    );
}

#[test]
fn unnamed_goal_does_not_skip_the_wait_and_late_scorer_cannot_replay_fallback() {
    let now = Instant::now();
    let mut track = DetailTracker::default();
    let mut game = game();
    track.observe(&game, &[], None, now);
    game.away_score = 1;
    let mut data = payload(0, 1);
    data["keyEvents"] = json!([{"type": {"type": "goal"}, "team": {"id": 20}}]);
    let unnamed = parse(&game, &data).unwrap();
    assert!(
        track
            .observe(&game, &[AWAY], Some(&unnamed), now)
            .is_empty()
    );
    let due = now + Duration::from_secs(35);
    assert_eq!(track.deadline(), Some(due));
    assert!(
        track
            .observe(&game, &[], None, due - Duration::from_millis(1))
            .is_empty()
    );
    let got = track.observe(&game, &[], None, due);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].event, AWAY);
    assert!(got[0].detail.is_none());
    assert!(
        track
            .observe(&game, &[], Some(&parse(&game, &goals()).unwrap()), due)
            .is_empty()
    );
    assert_eq!(track.deadline(), None);
}

#[test]
fn corrections_cancel_unresolved_goals_and_prevent_reusing_overturned_scorers() {
    let now = Instant::now();
    let mut track = DetailTracker::default();
    let mut game = game();
    let mut board = Tracker::default();
    let old = parse(&game, &goals()).unwrap();
    track.observe(&game, &board.observe(&game), None, now);
    game.away_score = 1;
    assert_eq!(
        track
            .observe(&game, &board.observe(&game), Some(&old), now)
            .len(),
        1
    );
    game.home_score = 1;
    let lagging = parse(&game, &payload(0, 1)).unwrap();
    track.observe(&game, &board.observe(&game), Some(&lagging), now);
    assert!(track.deadline().is_some());
    game.home_score = 0;
    game.away_score = 0;
    for _ in 0..2 {
        assert!(
            track
                .observe(&game, &board.observe(&game), Some(&old), now)
                .is_empty()
        );
    }
    assert_eq!(track.deadline(), None);
    game.away_score = 1;
    assert!(
        track
            .observe(&game, &board.observe(&game), Some(&old), now)
            .is_empty()
    );
    let mut fresh = goals();
    fresh["keyEvents"] = json!([{"id": "g4", "type": {"type": "goal"}, "team": {"id": 20},
        "clock": {"displayValue": "80'"}, "participants": [{"athlete": {"id": 7}}]}]);
    let got = track.observe(&game, &[], Some(&parse(&game, &fresh).unwrap()), now);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].detail.as_ref().unwrap().player, "Jen");
}

#[test]
fn commentary_only_substitution_resolves_both_players_and_ignores_the_reason() {
    let game = game();
    let mut data = payload(0, 0);
    data["commentary"] = json!([{
        "play": {"id": "m-2", "type": {"type": "substitution"}}, "time": {"displayValue": "71'"},
        "text": "Substitution, Away.Jen  REPLACES\tBo Because of injury."
    }]);
    let summary = parse(&game, &data).unwrap();
    let sub = &summary.events[0];
    assert_eq!((&*sub.player, &*sub.second), ("Jen", "Bo"));
    assert_eq!((&*sub.player_id, &*sub.second_id), ("7", "9"));
}

#[test]
fn fixture_period_covers_missing_summary_period_without_repeating_alerts() {
    let now = Instant::now();
    let mut game = game();
    let mut track = DetailTracker::default();
    let mut data = payload(0, 0);
    data["header"]["competitions"][0]["status"]["period"] = Value::Null;
    let summary = parse(&game, &data).unwrap();
    assert!(track.observe(&game, &[], Some(&summary), now).is_empty());
    game.period = 3;
    game.clock = "HT".into();
    assert!(track.observe(&game, &[], Some(&summary), now).is_empty());
    game.clock = "102'".into();
    assert_eq!(
        tags(&track.observe(&game, &[], Some(&summary), now)),
        ["extra_time"]
    );
    assert!(track.observe(&game, &[], Some(&summary), now).is_empty());
}

#[test]
fn fresh_commentary_emits_each_detail_once_and_joins_roster_participants() {
    let now = Instant::now();
    let game = game();
    let mut track = DetailTracker::default();
    let mut data = payload(0, 0);
    data["keyEvents"] =
        json!([{"id": "a", "clock": {"displayValue": "2'"}, "type": {"type": "yellow-card"}}]);
    assert!(
        track
            .observe(&game, &[], Some(&parse(&game, &data).unwrap()), now)
            .is_empty()
    );
    data["commentary"] = json!([
        {"play": {"id": "m-1", "type": {"type": "yellow-card"}}, "time": {"displayValue": "70'"},
         "text": "Bo (Away) is shown the yellow card."},
        {"play": {"id": "m-2", "type": {"type": "substitution"}}, "time": {"displayValue": "71'"},
         "text": "Substitution, Away. Jen replaces Bo."},
        {"play": {"id": "m-3", "type": {"type": "second-yellow-card"}}, "time": {"displayValue": "72'"}},
        {"play": {"id": "m-4", "type": {"type": "penalty---missed"}}, "time": {"displayValue": "73'"}},
        {"play": {"id": "m-5", "type": {"type": "var---cancelled"}}, "time": {"displayValue": "74'"},
         "text": "VAR Decision: No Goal."},
        {"play": {"id": "m-6", "type": {"type": "penalty---scored"}, "period": {"number": 5}}},
        {"play": {"id": "m-7", "type": {"type": "goal-overturned"}}, "text": "Goal! Home 1, Away 0."},
        {"play": {"id": "m-8", "type": {"type": "halftime"}}}
    ]);
    data["keyEvents"].as_array_mut().unwrap().push(json!({
        "id": "m-2",
        "type": {"type": "substitution"},
        "participants": [{"athlete": {"id": 7}}, {"athlete": {"id": 9}}]
    }));
    let summary = parse(&game, &data).unwrap();
    let got = track.observe(&game, &[], Some(&summary), now);
    assert_eq!(tags(&got), ["yellow", "substitution", "red", "miss", "var"]);
    assert!(got.iter().all(|n| n.event == MatchEvent::Detail));
    let card = got[0].detail.as_ref().unwrap();
    assert!(card.away);
    assert_eq!(card.player_id, "9");
    let sub = got[1].detail.as_ref().unwrap();
    assert_eq!((&*sub.player, &*sub.second), ("Jen", "Bo"));
    data["commentary"][0]["text"] = json!("Bo is shown a yellow card.");
    assert!(
        track
            .observe(&game, &[], Some(&parse(&game, &data).unwrap()), now)
            .is_empty()
    );
}

#[test]
fn stats_without_commentary_use_high_water_and_never_repeat_detailed_alerts() {
    let now = Instant::now();
    let game = game();
    let mut track = DetailTracker::default();
    let stats = |count: u8| {
        let mut data = payload(0, 0);
        data["boxscore"] = json!({"teams": [{"team": {"id": 20}, "statistics": [
            {"name": "wonCorners", "displayValue": count.to_string()},
            {"name": "redCards", "value": count}
        ]}]});
        data
    };
    let result = |t: &mut DetailTracker, data: Value| {
        t.observe(&game, &[], Some(&parse(&game, &data).unwrap()), now)
    };
    assert!(result(&mut track, stats(0)).is_empty());
    let got = result(&mut track, stats(1));
    assert_eq!(tags(&got), ["corner", "red"]);
    assert!(got.iter().all(|n| n.detail.as_ref().unwrap().away));
    assert!(result(&mut track, stats(0)).is_empty());
    assert!(result(&mut track, stats(1)).is_empty());
    let mut data = stats(2);
    data["commentary"] = json!([{"play": {"id": 11, "type": {"type": "red-card"}}}]);
    assert_eq!(tags(&result(&mut track, data)), ["red"]);
    let mut data = stats(3);
    data["keyEvents"] = json!([{"id": 12, "type": {"type": "corner-awarded"}}]);
    assert_eq!(tags(&result(&mut track, data)), ["corner", "red"]);
}

#[test]
fn play_clock_and_explicit_announcements_are_coalesced_by_period() {
    let now = Instant::now();
    let mut game = game();
    let mut track = DetailTracker::default();
    let mut data = payload(0, 0);
    let mut update = |game: &Fixture, data: &Value| {
        track.observe(game, &[], Some(&parse(game, data).unwrap()), now)
    };
    assert!(update(&game, &data).is_empty());
    game.clock = "90+1'".into();
    assert_eq!(tags(&update(&game, &data)), ["added_time"]);
    data["commentary"] = json!([
        {
            "text": "Fourth official has announced 4 minutes of added time.",
            "time": {"displayValue": "90'"}
        }
    ]);
    assert!(update(&game, &data).is_empty());
    game.clock = "91'".into();
    data["header"]["competitions"][0]["status"]["period"] = json!(3);
    assert_eq!(tags(&update(&game, &data)), ["extra_time"]);
    data["header"]["competitions"][0]["status"]["period"] = json!(5);
    assert_eq!(tags(&update(&game, &data)), ["shootout"]);
    assert!(update(&game, &data).is_empty());
}

#[test]
fn phase_notices_wait_for_final_summary_then_flush_goals_before_full_time() {
    let now = Instant::now();
    let mut game = game();
    let mut track = DetailTracker::default();
    game.live = false;
    track.observe(&game, &[], None, now);
    game.live = true;
    assert_eq!(
        track.observe(&game, &[MatchEvent::Kickoff], None, now)[0].event,
        MatchEvent::Kickoff
    );
    assert_eq!(
        track.observe(&game, &[MatchEvent::HalfTime], None, now)[0].event,
        MatchEvent::HalfTime
    );
    game.live = false;
    game.finished = true;
    game.home_score = 1;
    let mut summary = parse(&game, &payload(1, 0)).unwrap();
    assert!(
        track
            .observe(&game, &[HOME, MatchEvent::Final], Some(&summary), now)
            .is_empty()
    );
    summary.game.finished = true;
    let got = track.observe(&game, &[], Some(&summary), now);
    assert_eq!(
        got.iter().map(|n| n.event).collect::<Vec<_>>(),
        [HOME, MatchEvent::Final]
    );
    assert!(track.observe(&game, &[], Some(&summary), now).is_empty());
    assert_eq!(track.deadline(), None);
}

#[test]
fn no_summary_emits_goal_after_35_seconds_then_final_after_60_and_old_finals_are_silent() {
    let now = Instant::now();
    let mut game = game();
    let mut track = DetailTracker::default();
    track.observe(&game, &[], None, now);
    game.live = false;
    game.finished = true;
    game.away_score = 1;
    assert!(
        track
            .observe(&game, &[AWAY, MatchEvent::Final], None, now)
            .is_empty()
    );
    let at = |s| now + Duration::from_secs(s);
    assert_eq!(track.observe(&game, &[], None, at(35))[0].event, AWAY);
    assert_eq!(track.deadline(), Some(at(60)));
    assert!(track.observe(&game, &[], None, at(59)).is_empty());
    assert_eq!(
        track.observe(&game, &[], None, at(60))[0].event,
        MatchEvent::Final
    );
    game.id = "124".into();
    assert!(track.observe(&game, &[], None, at(61)).is_empty());
    assert_eq!(track.deadline(), None);
}

#[test]
fn opt_in_play_categories_have_separate_keys_and_ignore_shootout_conversions() {
    for (code, kind) in [
        ("offside", "offside"),
        ("corner-awarded", "corner"),
        ("foul-committed", "foul"),
        ("free-kick-won", "free_kick"),
        ("shot-on-target", "shot"),
        ("attempt-saved", "save"),
        ("delay-in-play", "injury"),
        ("penalty-awarded", "penalty"),
        ("unclassified", "other"),
        ("start-shootout", "shootout"),
        ("shootout-scored", ""),
        ("kickoff", ""),
        ("end-regular-time", ""),
    ] {
        let event = Event {
            code: code.into(),
            ..Default::default()
        };
        assert_eq!(category(&event), kind, "{code}");
    }
}
