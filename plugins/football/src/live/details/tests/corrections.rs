use super::*;

#[test]
fn fresh_scorer_can_lead_the_board_after_the_summary_catches_up() {
    let mut track = DetailTracker::default();
    let mut g = game();
    let now = Instant::now();
    g.away_score = 1;
    track.observe(&g, &[], Some(&parse(&g, &goals()).unwrap()), now);
    g.away_score = 0;
    track.observe(&g, &[], Some(&parse(&g, &payload(0, 0)).unwrap()), now);
    let mut fresh = parse(&g, &goals()).unwrap();
    fresh.events[0].id = "replacement".into();
    track.observe(&g, &[], Some(&fresh), now);
    g.away_score = 1;
    let got = track.observe(&g, &[AWAY], None, now);
    assert_eq!(got[0].detail.as_ref().unwrap().id, "replacement");
}

#[test]
fn first_live_observation_only_announces_a_recent_scoreless_kickoff() {
    let mut game = Fixture {
        kickoff_unix: 1000,
        clock: "1'".into(),
        ..game()
    };
    for (at, want) in [(999, false), (1000, true), (1090, true), (1091, false)] {
        let mut board = Tracker::default();
        assert_eq!(
            board.observe_at(&game, at).contains(&MatchEvent::Kickoff),
            want
        );
        assert!(board.observe_at(&game, at).is_empty());
    }
    game.home_score = 1;
    assert!(Tracker::default().observe_at(&game, 1030).is_empty());
    game.home_score = 0;
    game.status = "STATUS_HALFTIME".into();
    assert!(Tracker::default().observe_at(&game, 1030).is_empty());
}

fn update(
    board: &mut Tracker,
    details: &mut DetailTracker,
    mut game: Fixture,
    summary: Option<&Summary>,
    now: Instant,
) -> Vec<Notice> {
    let events = board.observe(&game);
    [game.home_score, game.away_score] = board.confirmed_score();
    details.observe(&game, &events, summary, now)
}

#[test]
fn opposite_goal_survives_a_mixed_rollback_even_at_full_time() {
    for finished in [false, true] {
        let now = Instant::now();
        let mut board = Tracker::default();
        let mut details = DetailTracker::default();
        let mut game = Fixture {
            home_score: 1,
            ..game()
        };
        update(&mut board, &mut details, game.clone(), None, now);
        game.home_score = 0;
        game.away_score = 1;
        game.live = !finished;
        game.finished = finished;
        let summary = parse(&game, &goals()).unwrap();
        if !finished {
            assert!(update(&mut board, &mut details, game.clone(), None, now).is_empty());
            assert_eq!(board.confirmed_score(), [1, 0]);
        }
        let result = update(&mut board, &mut details, game, Some(&summary), now);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].event, AWAY);
        assert_eq!(result[0].detail.as_ref().unwrap().player, "Bo");
        assert_eq!(score(&result[0].game), [0, 1]);
    }
}

#[test]
fn pending_goals_keep_the_valid_side_and_timeout_in_score_order() {
    for rollback in [false, true] {
        let now = Instant::now();
        let mut board = Tracker::default();
        let mut details = DetailTracker::default();
        let mut game = game();
        update(&mut board, &mut details, game.clone(), None, now);
        game.home_score = 1;
        game.away_score = 1;
        assert!(update(&mut board, &mut details, game.clone(), None, now).is_empty());
        if rollback {
            game.home_score = 0;
            for _ in 0..2 {
                assert!(update(&mut board, &mut details, game.clone(), None, now).is_empty());
            }
        }
        let result = update(
            &mut board,
            &mut details,
            game,
            None,
            now + Duration::from_secs(36),
        );
        let got: Vec<_> = result.iter().map(|n| (n.event, score(&n.game))).collect();
        if rollback {
            assert_eq!(got, [(AWAY, [0, 1])]);
        } else {
            assert_eq!(got, [(HOME, [1, 0]), (AWAY, [1, 1])]);
        }
    }
}

#[test]
fn partial_details_put_the_unknown_goal_before_a_named_equalizer() {
    let now = Instant::now();
    let mut track = DetailTracker::default();
    let mut g = game();
    track.observe(&g, &[], None, now);
    g.home_score = 1;
    g.away_score = 1;
    let mut s = parse(&g, &goals()).unwrap();
    s.events.retain(|e| e.score == Some([1, 1]));
    track.observe(&g, &[HOME, AWAY], Some(&s), now);
    let result = track.observe(&g, &[], None, now + Duration::from_secs(35));
    assert_eq!(result[0].event, AWAY);
    assert_eq!(score(&result[0].game), [0, 1]);
    assert!(result[1].detail.is_some());
}

#[test]
fn stale_scorer_first_learned_after_var_cannot_resolve_a_later_goal() {
    let now = Instant::now();
    let mut track = DetailTracker::default();
    let mut g = game();
    track.observe(&g, &[], None, now);
    g.away_score = 1;
    track.observe(&g, &[AWAY], None, now);
    g.away_score = 0;
    track.observe(&g, &[], None, now);
    let mut s = parse(&g, &goals()).unwrap();
    assert!(track.observe(&g, &[], Some(&s), now).is_empty());
    g.away_score = 1;
    assert!(track.observe(&g, &[AWAY], None, now).is_empty());
    s.events[0].id = "replacement".into();
    s.events[0].player = "Ada".into();
    let got = track.observe(&g, &[], Some(&s), now);
    assert_eq!(got[0].detail.as_ref().unwrap().player, "Ada");
}

#[test]
fn distinct_unidentified_corners_are_not_repeated_when_enriched() {
    let mut data = payload(0, 0);
    data["commentary"] = json!([
        {"sequence": 32, "time": {"displayValue": "2'"}, "text": "Corner, Away."},
        {"sequence": 33, "time": {"displayValue": "2'"}, "text": "Corner, Away."}
    ]);
    let g = game();
    let now = Instant::now();
    let mut tracker = DetailTracker::default();
    tracker.observe(&g, &[], Some(&parse(&g, &payload(0, 0)).unwrap()), now);
    let mut s = parse(&g, &data).unwrap();
    assert_eq!(
        tags(&tracker.observe(&g, &[], Some(&s), now)),
        ["corner", "corner"]
    );
    s.events[0].player = "Jen".to_owned();
    assert!(tracker.observe(&g, &[], Some(&s), now).is_empty());
    s.events[0].id = "seq:33".into();
    s.events[1].id = "seq:34".into();
    assert!(tracker.observe(&g, &[], Some(&s), now).is_empty());
    s.events[0].id = "123".into();
    s.events[1].id = "124".into();
    assert!(tracker.observe(&g, &[], Some(&s), now).is_empty());
    s.events.remove(0);
    s.events[0].id = "125".into();
    assert_eq!(tags(&tracker.observe(&g, &[], Some(&s), now)), ["corner"]);
}

#[test]
fn inserting_a_line_then_linking_a_card_and_both_sides_of_a_delay_only_alerts_once() {
    let g = game();
    let now = Instant::now();
    let mut tracker = DetailTracker::default();
    let mut data = payload(0, 0);
    tracker.observe(&g, &[], Some(&parse(&g, &data).unwrap()), now);
    let card = json!({
        "sequence": 8,
        "time": {"displayValue": "90'+2'"},
        "text": "Jen is shown the yellow card."
    });
    data["commentary"] = json!([card]);
    assert_eq!(
        tags(&tracker.observe(&g, &[], Some(&parse(&g, &data).unwrap()), now)),
        ["yellow"]
    );
    data["commentary"] = json!([
        {
            "sequence": 8,
            "time": {"displayValue": "90'+2'"},
            "text": "Delay in match because of an injury."
        },
        card
    ]);
    data["commentary"][1]["sequence"] = json!(9);
    assert_eq!(
        tags(&tracker.observe(&g, &[], Some(&parse(&g, &data).unwrap()), now)),
        ["injury"]
    );
    let delay = json!({
        "id": "22",
        "type": {"type": "start-delay"},
        "clock": {"displayValue": "90'+2'"}
    });
    data["commentary"][0]["play"] = delay.clone();
    data["commentary"][1]["play"] = json!({"id": "23", "type": {"type": "yellow-card"}});
    data["keyEvents"] = json!([delay, delay]);
    data["keyEvents"][1]["id"] = json!("24");
    let s = parse(&g, &data).unwrap();
    assert_eq!(s.events.len(), 2);
    assert!(tracker.observe(&g, &[], Some(&s), now).is_empty());
}
