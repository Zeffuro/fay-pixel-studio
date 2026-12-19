use super::MatchEvent::*;
use super::*;
use chrono::FixedOffset;
use serde_json::json;

pub(super) fn row() -> Value {
    json!({
        "id": "705449",
        "date": "2025-04-04T22:30Z",
        "competitions": [
            {
                "status": {
                    "type": {"name": "STATUS_IN_PROGRESS", "state": "in"},
                    "displayClock": "45’+3’"
                },
                "competitors": [
                    {
                        "homeAway": "away",
                        "team": {
                            "id": "142",
                            "shortDisplayName": "Feyenoord",
                            "abbreviation": "FEY"
                        },
                        "score": {"value": 1.0},
                        "shootoutScore": 4
                    },
                    {
                        "homeAway": "home",
                        "team": {"id": 140, "displayName": "AZ Alkmaar", "abbreviation": "AZ"},
                        "score": "0",
                        "shootoutScore": 3
                    }
                ]
            }
        ]
    })
}

#[test]
fn malformed_inputs_are_rejected_before_io() {
    for bad_date in [
        "20250229",
        "2025045",
        "2025-04-05",
        "2025040+",
        "20250405&limit=1",
    ] {
        assert!(fixtures("ned.1", bad_date).is_err());
    }
    assert!(clubs("ned.1/../other").is_err());
    assert!(fixtures("foo.example", "20250405").is_err());
}

#[test]
fn date_filter_uses_local_kickoff_and_sorts_deduplicated_rows() {
    let day = NaiveDate::from_ymd_opt(2025, 4, 5).unwrap();
    let east = FixedOffset::east_opt(7200).unwrap();
    let west = FixedOffset::west_opt(7 * 3600).unwrap();
    assert_eq!(
        scoreboard_days(day, east.local_minus_utc()).unwrap()[1],
        day.pred_opt().unwrap()
    );
    assert_eq!(
        scoreboard_days(day, west.local_minus_utc()).unwrap()[1],
        day.succ_opt().unwrap()
    );
    let mut later = row();
    later["id"] = json!(705450);
    later["date"] = json!("2025-04-05T16:30:00+02:00");
    let mut next = row();
    next["id"] = json!(705451);
    next["date"] = json!("2025-04-06T00:30Z");
    let rows = [later, row(), next, Value::Null, row()];
    let local = read_fixtures(&rows, day..=day, &east).unwrap();
    assert_eq!(local.len(), 2);
    assert_eq!(local[0].kickoff, "00:30");
    assert_eq!(local[1].kickoff, "16:30");
    let pacific = read_fixtures(&rows, day..=day, &west).unwrap();
    assert_eq!(pacific.len(), 2);
    assert_eq!(pacific[1].kickoff, "17:30");
    assert_eq!(pacific[0].kickoff_unix, local[1].kickoff_unix);
    assert_eq!(local[1].kickoff_unix - local[0].kickoff_unix, 16 * 3600);
    assert!(read_fixtures(&[Value::Null], day..=day, &east).is_err());
    assert!(read_fixtures(&[], day..=day, &east).unwrap().is_empty());
}

#[test]
fn club_directory_keeps_identity_and_sorts_display_names() {
    let clubs = read_clubs(&json!({"sports": [{"leagues": [{"teams": [
        {"team": {"id": "142", "shortDisplayName": "Feyenoord", "displayName": "Feyenoord Rotterdam"}},
        {"team": {"id": 142, "displayName": "Duplicate"}},
        {"team": {"id": 140, "displayName": "AZ Alkmaar"}},
        {"team": {"id": "missing"}}
    ]}]}]}))
    .unwrap();
    assert_eq!(clubs.len(), 2);
    assert_eq!(clubs[0].id, "140");
    assert_eq!(clubs[1].name, "Feyenoord");
    assert!(read_clubs(&json!({})).is_err());
}

#[test]
fn read_sides_by_role_and_require_real_live_scores() {
    let mut raw = row();
    let game = fixture(&raw, "00:30".into()).unwrap();
    assert_eq!(game.home, "AZ");
    assert_eq!(game.home_id, "140");
    assert_eq!(game.away, "FEY");
    assert_eq!(game.away_id, "142");
    assert_eq!((game.home_score, game.away_score), (0, 1));
    assert_eq!(game.clock, "45+3'");
    assert!(game.live);
    raw["competitions"][0]["competitors"][0]["score"] = json!({"displayValue": "2"});
    assert_eq!(fixture(&raw, String::new()).unwrap().away_score, 2);
    for score in [
        json!(-1),
        json!(100),
        json!(0.9),
        json!("invalid"),
        Value::Null,
    ] {
        raw["competitions"][0]["competitors"][0]["score"] = score;
        assert!(fixture(&raw, String::new()).is_none());
    }
    raw["status"] = json!({"type": {"state": "pre", "name": "STATUS_SCHEDULED"}});
    let scheduled = fixture(&raw, "20:30".into()).unwrap();
    assert!(!scheduled.live && !scheduled.finished);
    assert_eq!(scheduled.clock, "20:30");
}

#[test]
fn live_clock_uses_validated_minutes_and_periods() {
    let mut raw = row();
    let status = &mut raw["competitions"][0]["status"];
    status["period"] = json!("3");
    status["displayClock"] = json!("102′");
    let game = fixture(&raw, String::new()).unwrap();
    assert_eq!((game.clock.as_str(), game.period), ("102'", 3));
    for bad in ["stopped", "90:65", "45+100", ""] {
        raw["competitions"][0]["status"]["displayClock"] = json!(bad);
        assert!(fixture(&raw, String::new()).unwrap().clock.is_empty());
    }
}

#[test]
fn startup_switch_and_old_final_are_silent() {
    let mut game = fixture(&row(), String::new()).unwrap();
    let mut tracker = Tracker::default();
    assert!(tracker.observe(&game).is_empty());
    game.id = "42".into();
    game.home_score = 3;
    assert!(tracker.observe(&game).is_empty());
    let mut raw = row();
    raw["status"] = json!({
        "type": {"state": "post", "completed": true, "name": "STATUS_FULL_TIME"}
    });
    let finished = fixture(&raw, String::new()).unwrap();
    assert!(finished.finished && !finished.live);
    assert_eq!(finished.clock, "FT");
    assert!(tracker.observe(&finished).is_empty());
    assert!(tracker.observe(&finished).is_empty());
}

#[test]
fn phase_changes_and_goals_in_the_same_poll_arrive_in_order_once() {
    let mut tracker = Tracker::default();
    let mut game = Fixture {
        id: "1".into(),
        ..Fixture::default()
    };
    assert!(tracker.observe(&game).is_empty());
    game.live = true;
    game.away_score = 1;
    assert_eq!(tracker.observe(&game), [Kickoff, Goal { home: false }]);
    game.status = "STATUS_HALFTIME".into();
    game.home_score = 1;
    assert_eq!(tracker.observe(&game), [Goal { home: true }, HalfTime]);
    game.status = "STATUS_END_OF_PERIOD".into();
    assert!(tracker.observe(&game).is_empty());
    game.status = "STATUS_IN_PROGRESS".into();
    assert!(tracker.observe(&game).is_empty());
    game.live = false;
    game.finished = true;
    game.away_score = 2;
    assert_eq!(tracker.observe(&game), [Goal { home: false }, Final]);
    game.away_score = 3;
    assert!(tracker.observe(&game).is_empty());
}

#[test]
fn single_stale_poll_does_not_repeat_a_goal_but_confirmed_var_resets_score() {
    let mut game = fixture(&row(), String::new()).unwrap();
    let mut tracker = Tracker::default();
    assert!(tracker.observe(&game).is_empty());
    game.away_score = 0;
    assert!(tracker.observe(&game).is_empty());
    game.away_score = 1;
    assert!(tracker.observe(&game).is_empty());
    game.away_score = 0;
    assert!(tracker.observe(&game).is_empty());
    assert!(tracker.observe(&game).is_empty());
    game.away_score = 1;
    assert_eq!(tracker.observe(&game), [Goal { home: false }]);
}

#[test]
fn penalty_play_and_shootout_details_do_not_add_goals_to_the_scoreboard() {
    let mut raw = row();
    let mut tracker = Tracker::default();
    let observe =
        |tracker: &mut Tracker, row: &Value| tracker.observe(&fixture(row, String::new()).unwrap());
    assert!(observe(&mut tracker, &raw).is_empty());
    raw["competitions"][0]["competitors"][0]["score"] = json!("2");
    raw["competitions"][0]["details"] = json!([{"scoringPlay": true, "penaltyKick": true}]);
    assert_eq!(observe(&mut tracker, &raw), [Goal { home: false }]);
    raw["competitions"][0]["competitors"][0]["shootoutScore"] = json!(5);
    assert!(observe(&mut tracker, &raw).is_empty());
}

#[test]
#[ignore = "queries the public ESPN directory, scoreboard and lineups"]
fn espn_smoke() -> Result<()> {
    let clubs = clubs("ned.1")?;
    let club = clubs
        .iter()
        .find(|c| c.id == "142")
        .context("Missing Feyenoord")?;
    assert!(club.name.contains("Feyenoord"));
    let date = kickoff(&json!("2025-04-05T14:30Z"))
        .unwrap()
        .with_timezone(&Local)
        .format(DATE)
        .to_string();
    let fixtures = fixtures("ned.1", &date)?;
    let game = fixtures
        .iter()
        .find(|f| f.id == "705449")
        .context("Missing AZ v Feyenoord")?;
    assert_eq!(game.away_id, club.id);
    assert_eq!((game.home_score, game.away_score), (0, 1));
    let details = summary(game)?;
    assert!(
        details
            .events
            .iter()
            .any(|e| e.score == Some([0, 1]) && !e.player.is_empty())
    );
    assert!(details.players.len() >= 22);
    if let Some(next) = crate::upcoming::next(&club.id)? {
        assert!(next.home_id == club.id || next.away_id == club.id);
        println!("Next fixture {} {} {}", next.home, next.away, next.kickoff);
    }
    for lineup in lineups(game)? {
        assert_eq!(lineup.starters.len(), 11);
        assert!(lineup.starters.iter().all(|p| !p.number.is_empty()));
        assert!(!lineup.formation.is_empty());
        println!("{} starters in {}", lineup.starters.len(), lineup.formation);
    }
    for fixture in fixtures {
        println!("{fixture:?}");
        assert!(fixture.finished);
    }
    println!("{club:?} among {} clubs", clubs.len());
    Ok(())
}
