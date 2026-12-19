use super::*;
use serde_json::json;

fn fixture(status: Value) -> Value {
    json!({
        "header": {
            "id": "15",
            "competitions": [
                {
                    "date": "2026-03-16T23:45Z",
                    "status": {"type": status},
                    "competitors": [
                        {
                            "homeAway": "away",
                            "team": {
                                "id": "112",
                                "displayName": "Town United FC",
                                "abbreviation": "TOW"
                            },
                            "score": "0"
                        },
                        {
                            "homeAway": "home",
                            "team": {
                                "id": "12",
                                "displayName": "Town United",
                                "abbreviation": "TUN"
                            },
                            "score": "1"
                        }
                    ]
                }
            ]
        }
    })
}

#[test]
fn refreshed_competition_supersedes_stale_event_aliases_and_keeps_other_club_stats() -> Result<()> {
    let mut db = Store::open(Path::new(":memory:"))?;
    let mut old = fixture(json!({"state": "in"}));
    old["header"]["date"] = json!("2026-03-15T20:00Z");
    old["header"]["status"] = json!({"type": {"state": "in", "completed": false}});
    old["commentary"] = json!([{"text": "Full time"}]);
    old["boxscore"] = json!({"teams": [
        {"team": {"id": "112"}, "statistics": [{"name": "shots", "displayValue": "2"}]},
        {"team": {"id": "12"}, "statistics": [{"name": "shots", "displayValue": "1"}]}
    ]});
    db.put("ned.1", old, None)?;
    let mut current = fixture(json!({"state": "post", "completed": true}));
    current["commentary"] = json!([null, {}]);
    current["boxscore"] = json!({"teams": [
        {"team": {"id": "12"}, "statistics": [{"name": "shots", "displayValue": "8"}]}
    ]});
    let expected = archive::parse("ned.1", &current)?;
    db.put("ned.1", current, None)?;
    let (report, data) = db.read("15")?;
    assert!(report.game.finished);
    assert_eq!(report.game.kickoff_unix, expected.game.kickoff_unix);
    assert_eq!(db.list()?[0].phase, "final");
    assert_eq!(data["commentary"][0]["text"], "Full time");
    assert_eq!(report.stats[0], ["shots", "8", "2"]);
    Ok(())
}

fn legacy_bytes(status: Value) -> Result<Vec<u8>> {
    let mut data = fixture(status);
    data["padding"] = json!("x".repeat(8192));
    let mut z = ZlibEncoder::new(Vec::new(), Compression::none());
    z.write_all(&serde_json::to_vec(&data)?)?;
    Ok(z.finish()?)
}

#[test]
fn legacy_rows_are_indexed_once_and_unreadable_payloads_stay_searchable() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("matches.sqlite3");
    let db = Connection::open(&path)?;
    db.execute_batch(
        "CREATE TABLE games (
            id TEXT PRIMARY KEY, league TEXT NOT NULL, kickoff INTEGER NOT NULL,
            teams TEXT NOT NULL, title TEXT NOT NULL, payload BLOB NOT NULL
         );
         INSERT INTO games VALUES('11','all',0,'Bad data','Still here',x'0000');",
    )?;
    let bytes = legacy_bytes(json!({"completed": true, "state": "post"}))?;
    let kickoff = chrono::DateTime::parse_from_rfc3339("2026-03-16T23:45:00Z")?;
    db.execute(
        "INSERT INTO games VALUES('15','ned.1',?1,'Old search','Old title',?2),
                                 ('14','ned.1',?1,'Other teams','Mismatched ID',?2)",
        params![kickoff.timestamp(), bytes],
    )?;
    drop(db);

    let db = Store::open(&path)?;
    let rows = db.list()?;
    assert_eq!(
        rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["15", "14", "11"]
    );
    assert!(db.load("14").unwrap_err().to_string().contains("match ID"));
    assert_eq!(db.load("15")?.game.id, "15");
    assert_eq!(
        rows[0].date,
        kickoff
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M")
            .to_string()
    );
    assert_eq!(rows[0].teams, "Old search");
    assert_eq!(rows[0].title, "Old title");
    assert_eq!(rows[0].phase, "final");
    assert_eq!(
        rows[0].clubs,
        [
            ("12".into(), "Town United".into()),
            ("112".into(), "Town United FC".into()),
        ]
    );
    assert_eq!(rows[2].teams, "Bad data");
    assert_eq!(rows[2].title, "Still here");
    for row in &rows[1..] {
        assert_eq!(row.phase, "unknown");
        assert!(
            row.clubs
                .iter()
                .all(|(id, name)| id.is_empty() && name.is_empty())
        );
    }
    let original: Vec<u8> =
        db.0.query_row("SELECT payload FROM games WHERE id='15'", [], |r| r.get(0))?;
    assert_eq!(original, bytes);
    drop(db);

    let db = Store::open(&path)?;
    db.0.execute_batch("PRAGMA query_only=ON;")?;
    db.0.set_limit(Limit::SQLITE_LIMIT_LENGTH, 2048)?;
    assert!(db.load("15").is_err());
    let indexed = db.list()?;
    assert_eq!(indexed.len(), rows.len());
    assert_eq!(indexed[0].clubs, rows[0].clubs);
    assert_eq!(indexed[0].phase, "final");
    Ok(())
}

#[test]
fn legacy_replacements_and_edits_invalidate_only_derived_data() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("matches.sqlite3");
    let mut db = Store::open(&path)?;
    db.put("all", fixture(json!({"state": "pre"})), None)?;
    let older = Connection::open(&path)?;
    let bytes = legacy_bytes(json!({"state": "in", "name": "STATUS_END_OF_PERIOD"}))?;
    older.execute(
        "INSERT OR REPLACE INTO games VALUES('15','all',0,'Legacy','Changed',?1)",
        [bytes],
    )?;
    let row = db.list()?.remove(0);
    assert_eq!(row.title, "Changed");
    assert_eq!(row.phase, "half");
    older.execute("UPDATE games SET payload=x'00' WHERE id='15'", [])?;
    let row = db.list()?.remove(0);
    assert_eq!(row.phase, "unknown");
    assert!(row.clubs[0].0.is_empty());
    older.execute(
        "UPDATE games SET payload=?1 WHERE id='15'",
        [legacy_bytes(json!({"state": "in"}))?],
    )?;
    assert_eq!(db.list()?[0].phase, "live");
    older.execute("DELETE FROM games", [])?;
    assert!(db.list()?.is_empty());
    assert_eq!(
        older.query_row("SELECT count(*) FROM game_listing", [], |r| r
            .get::<_, i64>(0))?,
        0
    );
    Ok(())
}

#[test]
fn listing_tracks_accepted_fixture_state_and_rolls_back_with_the_match() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Store::open(&root.path().join("matches.sqlite3"))?;
    for (status, expected) in [
        (
            json!({"state": "other", "name": "STATUS_CANCELLED"}),
            "unknown",
        ),
        (json!({"state": "pre", "name": "STATUS_DELAYED"}), "pre"),
        (json!({"state": "in"}), "live"),
        (json!({"state": "in", "name": "STATUS_HALFTIME"}), "half"),
    ] {
        db.put("ned.1", fixture(status), None)?;
        let phase: String =
            db.0.query_row("SELECT phase FROM game_listing", [], |r| r.get(0))?;
        assert_eq!(phase, expected);
        assert_eq!(db.list()?[0].phase, expected);
    }
    db.0.execute_batch(
        "CREATE TRIGGER reject_listing BEFORE INSERT ON game_listing BEGIN
            SELECT RAISE(FAIL, 'rejected listing');
        END;",
    )?;
    let result = fixture(json!({"state": "post", "completed": true}));
    let error = db.put("ned.1", result.clone(), None).unwrap_err();
    assert!(error.to_string().contains("rejected listing"));
    assert_eq!(db.list()?[0].phase, "half");
    assert!(!db.load("15")?.game.finished);
    db.0.execute_batch("DROP TRIGGER reject_listing")?;
    db.put("ned.1", result, None)?;
    db.put("all", fixture(json!({"state": "in"})), None)?;
    let row = db.list()?.remove(0);
    assert_eq!(row.phase, "final");
    assert_eq!(row.title, "TUN 1-0 TOW");
    assert_eq!(row.teams, "Town United Town United FC 12 112");
    Ok(())
}

fn squads() -> Value {
    let mut data = fixture(json!({"state": "in"}));
    data["rosters"] = json!([
        {"team":{"id":112},"formation":"5-3-2","roster":[
            {"athlete":{"id":41,"displayName":"Alex"},"jersey":"8","starter":true}
        ]},
        {"team":{"id":"12"},"formation":"4-3-3","roster":[
            {"athlete":{"id":"7","displayName":"Alex",
                "headshot":{"href":"https://a.espncdn.com/i/headshots/soccer/7.png"}},
             "jersey":"10","starter":true,"position":{"displayName":"Forward"},
             "stats":[{"name":"Shots","value":2}]},
            {"athlete":{"id":8,"displayName":"Lee"},"starter":true}
        ]}
    ]);
    data
}

#[test]
fn partial_summaries_keep_the_other_club_and_merge_only_matching_players() -> Result<()> {
    let mut db = Store::open(Path::new(":memory:"))?;
    db.put("ned.1", squads(), None)?;
    let mut partial = fixture(json!({"state": "post", "completed": true}));
    partial["header"]["competitions"][0]["competitors"][0]["score"] = json!("2");
    partial["rosters"] = json!([
        {"team": {"id": 12}, "roster": [
            {"athlete": {"id": 7, "displayName": "Alexander"}, "stats": [], "starter": false},
            {"athlete": {"id": "8", "displayName": "Lee"}, "jersey": "2"}
        ]},
        {"team": {"id": "12"}, "formation": "   ", "roster": []},
        {"team": {"id": "999", "displayName": "Town United FC"}, "roster": [
            {"athlete": {"id": 41, "displayName": "Wrong club"}}
        ]}
    ]);
    db.put("all", partial.clone(), Some("15"))?;
    for rows in [
        json!([]),
        json!([{"team": {"id": "112"}, "roster": []}, {"team": {"id": "12"}, "formation": ""}]),
        json!([{"team": {"id": 12}, "roster": [{"athlete": {"id": "bad", "displayName": "Invalid"}}]}]),
    ] {
        partial["rosters"] = rows;
        db.put("all", partial.clone(), Some("15"))?;
    }
    db.put("all", squads(), None)?;
    let (report, snapshot) = db.load_report("15")?;
    let data: Value = serde_json::from_str(&snapshot.unwrap())?;
    assert_eq!(data["rosters"].as_array().unwrap().len(), 2);
    assert_eq!(report.formations, ["4-3-3", "5-3-2"]);
    assert_eq!(report.players.len(), 3);
    let player = report.players.iter().find(|p| p.id == "7").unwrap();
    assert!(!player.away && !player.starter);
    assert_eq!(player.name, "Alexander");
    assert_eq!(player.position, "Forward");
    assert_eq!(player.jersey, "10");
    assert!(player.headshot.ends_with("/7.png"));
    assert_eq!(player.stats[0], ["Shots", "2"]);
    let other = report.players.iter().find(|p| p.away).unwrap();
    assert_eq!(other.name, "Alex");
    assert!(other.starter);
    assert_eq!(other.jersey, "8");
    let row = db.list()?.remove(0);
    assert_eq!(row.phase, "final");
    assert_eq!(row.title, "TUN 1-2 TOW");
    assert_eq!(row.league, "ned.1");
    Ok(())
}

#[test]
fn corrected_rosters_replace_membership_order_and_alternate_details() -> Result<()> {
    let mut db = Store::open(Path::new(":memory:"))?;
    db.put("ned.1", squads(), None)?;
    let mut next = fixture(json!({"state": "in"}));
    next["rosters"] = json!([
        {"team": {"displayName": "Town United"}, "formation": "4-4-2", "roster": [
            {"athlete": {"id": "9", "displayName": "Lee"}, "starter": true},
            {"athlete": {"id": 7, "fullName": "Alexander", "jersey": 17},
             "position": {"abbreviation": "MF"}, "statistics": [{"name": "Shots", "value": 0}]},
            {"athlete": {"id": "7", "displayName": "Duplicate"}}
        ]},
        {"team": {"id": "112"}, "formation": "3-5-2", "roster": [
            {"athlete": {"id": "8", "displayName": "Lee"}}
        ]}
    ]);
    db.put("ned.1", next, None)?;
    let report = db.load("15")?;
    assert_eq!(report.formations, ["4-4-2", "3-5-2"]);
    let players = &report.players;
    assert_eq!(
        players.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
        ["9", "7", "8"]
    );
    assert_eq!(players[1].name, "Alexander");
    assert_eq!(players[1].jersey, "17");
    assert_eq!(players[1].position, "MF");
    assert_eq!(players[1].stats[0], ["Shots", "0"]);
    assert!(!players[1].starter);
    assert!(players[2].away && !players[2].starter);
    Ok(())
}

#[test]
fn missing_side_stays_attached_when_a_club_name_changes() -> Result<()> {
    let mut db = Store::open(Path::new(":memory:"))?;
    let mut initial = squads();
    initial["rosters"][0]["team"] = json!({"displayName": "Town United FC"});
    db.put("ned.1", initial, None)?;
    let mut next = fixture(json!({"state": "in"}));
    next["header"]["competitions"][0]["competitors"][0]["team"]["displayName"] = json!("Town FC");
    db.put("ned.1", next, None)?;
    let report = db.load("15")?;
    assert_eq!(report.game.away_name, "Town FC");
    assert_eq!(report.formations[1], "5-3-2");
    assert!(report.players.iter().any(|p| p.away && p.id == "41"));
    Ok(())
}

#[test]
fn oversized_combined_roster_and_mismatched_stored_ids_cannot_overwrite_a_match() -> Result<()> {
    let mut db = Store::open(Path::new(":memory:"))?;
    db.put("ned.1", squads(), None)?;
    let mut next = fixture(json!({"state": "post", "completed": true}));
    let players: Vec<_> = (100..228)
        .map(|id| json!({"athlete": {"id": id, "displayName": "Player"}}))
        .collect();
    next["rosters"] = json!([{"team": {"id": 12}, "roster": players}]);
    assert!(
        db.put("ned.1", next, None)
            .unwrap_err()
            .to_string()
            .contains("Too many players")
    );
    assert_eq!(db.load("15")?.players.len(), 3);
    assert_eq!(db.list()?[0].phase, "live");

    db.0.execute("UPDATE games SET id='14'", [])?;
    let mut changed = squads();
    changed["header"]["id"] = json!("14");
    assert!(
        db.put("ned.1", changed, Some("14"))
            .unwrap_err()
            .to_string()
            .contains("match ID")
    );
    assert!(db.load_report("14").is_err());
    assert_eq!(Store::raw(&db.0, "14")?.unwrap().1, squads());
    Ok(())
}
