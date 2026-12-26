use super::*;

fn sample() -> Value {
    json!({
        "header": {
            "id": "123",
            "competitions": [
                {
                    "date": "2026-12-16T17:45Z",
                    "status": {
                        "type": {"name": "STATUS_FULL_TIME", "state": "post", "completed": true}
                    },
                    "competitors": [
                        {
                            "homeAway": "away",
                            "team": {"id": "20", "shortDisplayName": "Away"},
                            "score": {"value": 1.0},
                            "linescores": [{"displayValue": "1"}]
                        },
                        {
                            "homeAway": "home",
                            "team": {"id": 10, "displayName": "Home"},
                            "score": "2",
                            "linescores": [{"displayValue": "0"}]
                        }
                    ]
                }
            ]
        }
    })
}

#[test]
fn placeholder_events_allow_details_and_a_stale_live_header_cannot_confirm_a_final() {
    let mut payload = sample();
    let game = parse("ned.1", &payload).unwrap().game;
    payload["scoreboard"] = payload["header"].clone();
    payload["header"]["competitions"][0]["status"]["type"] =
        json!({"state": "in", "completed": false});
    payload["scoreboard"]["competitions"][0]["details"] =
        json!([{"text": "A saved event", "id": 123}]);
    payload["keyEvents"] = json!([{}]);
    payload["commentary"] = json!([null]);
    let report = parse("ned.1", &payload).unwrap();
    assert!(report.game.finished);
    assert!(!confirms_final(&payload, &game));
    assert!(!report.has_plays(&payload["keyEvents"]));
    assert!(report.events.iter().any(|e| e.detail == "A saved event"));
}

fn participants(code: &str, detail: &str, ids: &[u8]) -> Match {
    let mut payload = sample();
    payload["rosters"] = json!([
        {"team": {"id": 10}, "roster": [
            {"jersey": "7", "athlete": {"id": 10, "displayName": "Eerste Speler"}},
            {"jersey": "9", "athlete": {"id": 20, "displayName": "Tweede Speler"}},
            {"jersey": "18", "athlete": {"id": 30, "displayName": "José"}},
        ]},
        {"team": {"id": 20}, "roster": [
            {"jersey": "17", "athlete": {"id": 40, "displayName": "José Díaz"}},
        ]}
    ]);
    let people: Vec<_> = ids
        .iter()
        .map(|id| json!({"athlete": {"id": id}}))
        .collect();
    payload["keyEvents"] = json!([{"id": "4", "type": {"type": code}, "clock": {"displayValue": "24'"},
        "text": detail, "participants": people}]);
    parse("ned.1", &payload).unwrap()
}

#[test]
fn archive_facts_keep_python_wall_time_and_localize_absolute_checks() {
    let mut payload = sample();
    payload["header"]["competitions"][0]["venue"] = json!({"address": {"city": "Breda"}});
    payload["gameInfo"] = json!({"venue": {"fullName": "Stadium"}});
    payload["studio_checked_at"] = json!("17-12-2026 23:59");
    let m = parse("ned.1", &payload).unwrap();
    assert_eq!(m.city, "Breda");
    assert_eq!(m.venue, "Stadium");
    assert_eq!(m.checked_at.unwrap().to_string(), "2026-12-17 23:59:00");
    assert!(m.has_summary);
    let stamp = "2026-12-17T22:59:00Z";
    payload["studio_checked_at"] = json!(stamp);
    assert_eq!(
        parse("ned.1", &payload).unwrap().checked_at.unwrap(),
        stamp
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap()
            .with_timezone(&Local)
            .naive_local()
    );
    payload["studio_checked_at"] = json!("invalid");
    assert!(parse("ned.1", &payload).unwrap().checked_at.is_none());
}

#[test]
fn shared_names_dont_identify_a_player_but_distinct_ids_do() {
    let mut payload = sample();
    payload["rosters"] = json!([{"team": {"id": 10}, "roster": [
        {"jersey": "4", "athlete": {"id": 101, "displayName": "Alex Lee"}},
        {"jersey": "6", "athlete": {"id": 102, "displayName": "Alex Lee"}}
    ]}]);
    payload["keyEvents"] = json!([{"id": "4", "type": {"type": "yellow-card"},
        "clock": {"displayValue": "24'"}, "text": "Alex Lee is shown the yellow card.",
        "participants": [{"athlete": {"displayName": "Alex Lee"}}]}]);
    let m = parse("ned.1", &payload).unwrap();
    assert_eq!(m.events[0].player, "Alex Lee");
    assert!(m.events[0].player_id.is_empty());
    assert_eq!(m.events[0].participants(&m.players), [None, None]);
    payload["keyEvents"][0]["participants"][0]["athlete"]["id"] = json!(102);
    let m = parse("ned.1", &payload).unwrap();
    assert_eq!(m.events[0].participants(&m.players), [Some(1), None]);
}

#[test]
fn paired_foul_commentary_uses_the_corroborated_offender() {
    let mut data = sample();
    let play = json!({"id": "5", "type": {"type": "foul"}, "team": {"displayName": "Home"},
    "text": "Foul by Alex (Home).", "participants": [
        {"athlete": {"displayName": "Alex"}}, {"athlete": {"displayName": "Chris"}}
    ]});
    data["commentary"] = json!([
        {"text": "Foul by Chris (Away).", "play": play},
        {"text": "Foul by Alex (Home).", "play": play}
    ]);
    let m = parse("ned.1", &data).unwrap();
    assert_eq!(m.events.len(), 1);
    let e = &m.events[0];
    assert_eq!(e.detail, "Foul by Alex (Home).");
    assert_eq!((&*e.player, &*e.second, e.away), ("Alex", "Chris", false));
}

#[test]
fn foul_description_links_both_jerseys_and_preserves_offender_first() {
    let text = "Foul by Eerste Speler. Tweede Speler wins a free kick.";
    for ids in [&[10][..], &[20, 10], &[0, 10], &[]] {
        let m = participants("foul", text, ids);
        let e = &m.events[0];
        assert_eq!((&*e.player_id, &*e.second_id), ("10", "20"));
        let scene = crate::cards::event(&m, e, 4400);
        let cards = &scene.layers[0].settings["cards"];
        for (i, id, name, number) in [
            (0, "10", "Eerste Speler", "7"),
            (1, "20", "Tweede Speler", "9"),
        ] {
            assert_eq!(cards[i]["player_id"], id);
            assert_eq!(cards[i]["clock"], "24'");
            assert_eq!(cards[i]["name"], name);
            assert_eq!(cards[i]["number"], number);
        }
    }
}

#[test]
fn foul_does_not_name_a_victim_as_the_offender_or_guess_from_conflicting_ids() {
    let won = "Tweede Speler wins a free kick in the defensive half.";
    for (ids, expected) in [
        (&[20][..], ("", "20")),
        (&[20, 10], ("10", "20")),
        (&[], ("", "20")),
    ] {
        let m = participants("foul", won, ids);
        let e = &m.events[0];
        assert_eq!((&*e.player_id, &*e.second_id), expected);
    }
    let m = participants("foul", "Foul by Jose Diaz (Away).", &[10, 20]);
    let e = &m.events[0];
    assert_eq!((&*e.player, &*e.player_id), ("José Díaz", "40"));
    assert!(e.away && e.second.is_empty() && e.second_id.is_empty());
}

#[test]
fn commentary_links_longest_whole_roster_names_without_assigning_match_phases() {
    let detail = "Attempt saved. JOSE DIAZ (Away) shoots. Assisted by Eerste Speler.";
    let m = participants("shot-saved", detail, &[]);
    let e = &m.events[0];
    assert_eq!((&*e.player_id, &*e.second_id), ("40", "10"));
    assert!(e.away);
    for (kind, detail) in [
        ("shot-saved", "Josef wins."),
        ("kickoff", "Eerste Speler kicks off."),
    ] {
        let m = participants(kind, detail, &[]);
        assert!(m.events[0].player.is_empty());
    }
}

#[test]
fn scorer_keeps_the_accented_assist_and_ignores_partial_names() {
    for (name, id) in [("Jose Diaz", "40"), ("José Díaz", "40"), ("Joséf", "")] {
        let detail = format!("Goal! Home 1, Away 0. Eerste Speler (Home). Assisted by {name}.");
        let m = participants("goal", &detail, &[10]);
        let e = &m.events[0];
        assert_eq!(e.second_id, id);
        assert_eq!(e.assist, if id.is_empty() { "" } else { "José Díaz" });
    }
}

#[test]
fn delayed_review_does_not_credit_a_later_goal_to_the_wrong_scorer() {
    let mut payload = sample();
    payload["keyEvents"] = json!([
        {
            "type": {"type": "goal"},
            "clock": {"displayValue": "15'"},
            "homeScore": 1,
            "awayScore": 0,
            "team": {"id": "10"}
        },
        {
            "type": {"type": "var"},
            "text": "VAR Decision: No Goal",
            "clock": {"displayValue": "17'"}
        },
        {
            "type": {"type": "goal"},
            "clock": {"displayValue": "60'"},
            "homeScore": 1,
            "awayScore": 0,
            "team": {"id": "10"}
        }
    ]);
    let m = parse("ned.1", &payload).unwrap();
    assert_eq!(
        m.events
            .iter()
            .filter(|e| e.score.is_some())
            .map(|e| e.clock.trim_end_matches(char::from(39)))
            .collect::<Vec<_>>(),
        ["60"]
    );
}

#[test]
fn rejects_bad_identifiers_and_mismatched_metadata() {
    for invalid in ["", "8/2", "7?event=5", "1 2", "000000000000000000000"] {
        assert!(fetch("ned.1", invalid).is_err());
    }
    assert!(fetch("example.org", "123").is_err());
    assert!(parse("", &Value::Null).is_err());
    let mut payload = sample();
    payload["scoreboard"] = json!({"id": "124"});
    assert!(parse("ned.1", &payload).is_err());
    payload["scoreboard"] = Value::Null;
    payload["header"]["competitions"][0]["competitors"][0]["team"]["id"] = json!("10");
    assert!(parse("ned.1", &payload).is_err());
    let mut payload = sample();
    payload["commentary"] = Value::Array(vec![Value::Null; 2049]);
    assert!(parse("", &payload).is_err());
}

#[test]
fn commentary_uses_key_participants_and_orders_added_time_before_the_second_half() {
    let mut payload = sample();
    payload["commentary"] = json!([
        {"text": "Goal! Home 1, Away 1. Abe (Home) scores.", "time": {"displayValue": "46'"},
            "play": {"id": 12, "type": {"type": "goal"}, "period": {"number": 2}}},
        {"text": "Goal! Home 0, Away 1. Jo (Away) scores.", "time": {"displayValue": "45’+3’"},
            "play": {"id": 11, "type": {"type": "goal"}, "period": {"number": 1}}}
    ]);
    payload["keyEvents"] = json!([
        {
            "id": "11",
            "type": {"type": "goal"},
            "clock": {"displayValue": "45'+3'"},
            "team": {"id": 20},
            "participants": [
                {"athlete": {"id": 9, "displayName": "Jo"}},
                {"athlete": {"id": 6, "displayName": "Bo"}}
            ]
        },
        {
            "id": 12,
            "type": {"type": "goal"},
            "clock": {"displayValue": "46'"},
            "team": {"id": 10},
            "participants": [{"athlete": {"id": "7", "displayName": "Abe"}}]
        },
        {
            "id": 13,
            "type": {"type": "own-goal"},
            "clock": {"displayValue": "90+4'"},
            "team": {"id": 20},
            "text": "Own Goal by A. Player, Away. Home 2, Away 1."
        }
    ]);
    let m = parse("ned.1", &payload).unwrap();
    assert_eq!(m.half_score, "0-1");
    assert_eq!(m.events.len(), 3);
    assert_eq!(
        m.events.iter().filter_map(|e| e.score).collect::<Vec<_>>(),
        [[0, 1], [1, 1], [2, 1]]
    );
    let first = &m.events[0];
    assert!(first.away);
    assert_eq!(first.clock, "45+3'");
    assert_eq!(first.player_id, "9");
    assert_eq!(first.assist, "Bo");
    assert_eq!(first.second_id, "6");
    assert_eq!(m.events[2].kind, Kind::OwnGoal);
    assert_eq!(m.events[2].player, "A. Player");
    assert!(!m.events[2].away);
}

#[test]
fn scoring_alias_keeps_the_portrait_id_and_name_on_the_reported_goal() {
    for reverse in [false, true] {
        for scorer in [json!({"displayName": "SKY"}), json!({"id": 5})] {
            let mut payload = sample();
            let mut plays = vec![
                json!({
                    "type": {"type": "penalty-scored"},
                    "clock": {"displayValue": "24'"},
                    "team": {"id": 10},
                    "participants": [{"athlete": {"id": 5, "displayName": "Sky"}}]
                }),
                json!({
                    "type": {"type": "goal"},
                    "clock": {"displayValue": "24'"},
                    "text": "Goal! Home 2, Away 0.",
                    "participants": [{"athlete": scorer}]
                }),
            ];
            if reverse {
                plays.reverse();
            }
            payload["keyEvents"] = Value::Array(plays);
            let m = parse("ned.1", &payload).unwrap();
            assert_eq!(m.events.len(), 1);
            let goal = &m.events[0];
            assert_eq!(goal.kind, Kind::Penalty);
            assert_eq!(goal.score, Some([2, 0]));
            assert_eq!(goal.player_id, "5");
            assert!(goal.player.eq_ignore_ascii_case("Sky"));
        }
    }
}

#[test]
fn rejects_cancelled_goals_and_shootouts_and_combines_penalty_aliases_in_either_order() {
    for reverse in [false, true] {
        let mut payload = sample();
        let mut rows = vec![
            json!({
                "id": "1",
                "type": {"type": "penalty---scored"},
                "clock": {"displayValue": "24'"},
                "team": {"id": "10"},
                "participants": [{"athlete": {"id": "5", "displayName": "Sky"}}]
            }),
            json!({
                "id": "2",
                "type": {"type": "goal"},
                "clock": {"displayValue": "24'"},
                "text": "Goal! Home 1, Away 0.",
                "participants": [{"athlete": {"id": 5, "displayName": "SKY"}}]
            }),
        ];
        if reverse {
            rows.reverse();
        }
        rows.extend([
            json!({
                "type": {"type": "deleted-after-review"},
                "clock": {"displayValue": "10'"},
                "text": "Own Goal by Sky, Away. Home 1, Away 0."
            }),
            json!({
                "type": {"type": "goal"},
                "clock": {"displayValue": "37'"},
                "team": {"id": "20"}
            }),
            json!({
                "type": {"type": "var---referee-decision-cancelled"},
                "clock": {"displayValue": "37'"},
                "text": "VAR Decision: No Goal Home 1-0 Away."
            }),
            json!({"type": {"type": "penalty---saved"}, "clock": {"displayValue": "38'"}}),
            json!({
                "type": {"type": "goal"},
                "clock": {"displayValue": "68'"},
                "team": {"id": "10"}
            }),
            json!({
                "type": {"type": "penalty---scored"},
                "team": {"id": "20"},
                "period": {"number": 5}
            }),
            json!({
                "type": {"type": "penalty---scored"},
                "team": {"id": "20"},
                "shootout": true
            }),
        ]);
        payload["keyEvents"] = Value::Array(rows);
        let m = parse("ned.1", &payload).unwrap();
        assert_eq!(
            m.events.iter().map(|e| e.kind).collect::<Vec<_>>(),
            [
                Kind::Penalty,
                Kind::Var,
                Kind::Miss,
                Kind::Goal,
                Kind::Other,
                Kind::Other
            ]
        );
        assert_eq!(
            m.events.iter().filter_map(|e| e.score).collect::<Vec<_>>(),
            [[1, 0], [2, 0]]
        );
    }
}

#[test]
fn partial_history_uses_reported_scores_without_guessing_an_unknown_team() {
    let mut payload = sample();
    payload["keyEvents"] = json!([
        {"type": {"type": "goal"}, "clock": {"displayValue": "20'"}},
        {"type": {"type": "goal"}, "clock": {"displayValue": "24'"}, "team": {"id": 20}},
        {"type": {"type": "goal"}, "clock": {"displayValue": "25'"}, "homeScore": 1, "awayScore": "1"},
        {"type": {"type": "goal"}, "clock": {"displayValue": "26'"}, "text": "Goal! Home 1, Away 1."},
        {"type": {"type": "goal"}, "clock": {"displayValue": "30'"}, "team": {"id": 10}}
    ]);
    let m = parse("ned.1", &payload).unwrap();
    assert_eq!(
        m.events.iter().map(|e| e.score).collect::<Vec<_>>(),
        [None, None, Some([1, 1]), Some([2, 1])]
    );
}

#[test]
fn scoreboard_fallback_reads_athletes_and_team_statistics_in_home_away_order() {
    let mut event = sample()["header"].take();
    let competition = &mut event["competitions"][0];
    competition["status"]["type"] = json!({"state": "post", "completed": true});
    competition["details"] = json!([
        {"clock": {"displayValue": "42'"}, "team": {"id": "20"}, "scoringPlay": true,
         "athletesInvolved": [{"id": 7, "displayName": "Jo"}]},
        {"clock": {"displayValue": "45'"}, "yellowCard": true},
        {"clock": {"displayValue": "57'"}, "redCard": true}
    ]);
    let p = json!({"scoreboard": event, "competition": "ned.cup", "boxscore": {"teams": [
        {"team": {"id": 20}, "statistics": [{"name": "shots", "label": "Shots", "displayValue": "13"}]},
        {"team": {"id": 10}, "statistics": [{"name": "shots", "value": 7}]}
    ]}});
    let m = parse("all", &p).unwrap();
    assert_eq!(m.game.league, "ned.cup");
    assert!(m.game.finished);
    assert_eq!(m.stats, [["Shots", "7", "13"]]);
    assert_eq!(m.stat_keys, ["shots"]);
    assert_eq!(m.events[0].player, "Jo");
    assert_eq!(m.events[0].score, Some([0, 1]));
    assert_eq!(m.events[1].kind, Kind::Yellow);
    assert_eq!(m.events[2].kind, Kind::Red);
}

#[test]
fn player_records_keep_reserves_and_link_both_substitution_participants() {
    let mut payload = sample();
    payload["rosters"] = json!([
        {"team":{"id":20},"formation":"4-2-3-1","roster":[
            {"starter":true,"jersey":"09","athlete":{"id":9,"fullName":"Jo","headshot":{"href":"https://a.espncdn.com/i/headshots/soccer/players/full/9.png"}},
                "position":{"name":"Forward"},"formationPlace":"11","stats":[{"name":"shots","displayName":"Shots","value":2}]},
            {"formationPlace":255,"athlete":{"id":7,"displayName":"Abe","headshot":{"href":"file:///local"}}},
            {"athlete":{"id":"7","displayName":"Duplicate"}}]},
        {"team":{"id":"10"},"formation":"4-3-3"},
        {"team":{"id":77},"roster":[{"athlete":{"id":4,"displayName":"Other"}}]}
    ]);
    payload["keyEvents"] = json!([{"type": {"type": "substitution"},
        "text": "Substitution, Away. Abe replaces Jo because of injury."}]);
    let m = parse("ned.1", &payload).unwrap();
    assert_eq!(m.formations, ["4-3-3", "4-2-3-1"]);
    assert_eq!(m.players.len(), 2);
    let jo = &m.players[0];
    assert!(jo.starter && jo.away && !jo.headshot.is_empty());
    assert_eq!(jo.jersey, "09");
    assert_eq!(jo.position, "Forward");
    assert_eq!(jo.formation_place, Some(11));
    assert_eq!(m.players[1].formation_place, None);
    assert_eq!(jo.stats, [["Shots", "2"]]);
    assert!(!m.players[1].starter && m.players[1].headshot.is_empty());
    assert_eq!(m.events[0].player_id, "7");
    assert_eq!(m.events[0].second_id, "9");
}

#[test]
fn result_without_any_plays_gets_missing_phases_and_final_clock() {
    let payload = json!({
        "scoreboard": {
            "id": "401932626",
            "date": "2026-12-16T19:00Z",
            "competitions": [
                {
                    "status": {"type": {"state": "post", "completed": true}},
                    "competitors": [
                        {
                            "homeAway": "home",
                            "team": {"id": "9987", "shortDisplayName": "GVVV"},
                            "score": {"value": 0.0}
                        },
                        {
                            "homeAway": "away",
                            "team": {"id": "142", "shortDisplayName": "Feyenoord"},
                            "score": {"value": 3.0}
                        }
                    ]
                }
            ]
        }
    });
    let m = parse("ned.cup", &payload).unwrap();
    assert_eq!(
        m.events
            .iter()
            .map(|e| (e.code.as_str(), e.clock.as_str()))
            .collect::<Vec<_>>(),
        [
            ("kickoff", "0'"),
            ("halftime", ""),
            ("end-regular-time", "90'")
        ]
    );
    assert_eq!(m.timing[1].end_clock, "90'");
}

#[test]
fn report_adds_only_missing_phases_and_preserves_explicit_fields() {
    let mut payload = sample();
    payload["header"]["id"] = json!("401932626");
    let teams = &mut payload["header"]["competitions"][0]["competitors"];
    teams[0]["team"]["id"] = json!("142");
    teams[1]["team"]["id"] = json!("9987");
    teams[0]["score"] = json!(3);
    teams[1]["score"] = json!(0);
    payload["supplement"] = json!({"attendance": 5310});
    payload["gameInfo"] = json!({"venue": {"fullName": "Sportpark Panhuis"}, "attendance": 0});
    payload["keyEvents"] = json!([
        {"type": {"type": "kickoff", "text": "Start"}, "clock": {"displayValue": "0'"}},
        {"type": {"type": "goal"}, "team": {"id": "142"}, "clock": {"displayValue": "53'"}}
    ]);
    let m = parse("ned.cup", &payload).unwrap();
    assert_eq!(m.events.len(), 4);
    assert_eq!(m.events[0].label, "Start");
    assert_eq!(m.events[2].assist, "Sem Steijn");
    assert_eq!(m.events[3].clock, "90'");
    assert_eq!(m.attendance, "5310");
    assert_eq!(m.referee, "Dennis Higler");
    assert_eq!(m.venue, "Sportpark Panhuis");
    assert_eq!(m.half_score, "0–1");
    assert!(m.report_source.starts_with("https://www.gvvv.nl/"));
}
