use super::{Fixture, Result, Store, archive};
use serde_json::{Value, json};

pub(super) fn save(
    db: &mut Store,
    game: &Fixture,
    row: Value,
    cancelled: impl Fn() -> bool,
    mut fetch: impl FnMut(&str, &str) -> Result<Value>,
) -> Result<Option<(String, bool)>> {
    if db.complete(game)? {
        return Ok(None);
    }
    let mut data = json!({});
    for code in [game.league.as_str(), "all"] {
        if cancelled() {
            return Ok(None);
        }
        let Ok(summary) = fetch(code, &game.id) else {
            continue;
        };
        if archive::confirms_final(&summary, game) && archive::parse(&game.league, &summary).is_ok()
        {
            data = summary;
            break;
        }
    }
    if cancelled() {
        return Ok(None);
    }
    let score_only = !data["header"].is_object();
    super::stamp(&mut data);
    data["scoreboard"] = row;
    data["competition"] = game.league.clone().into();
    let id = db.put(&game.league, data, Some(&game.id))?;
    Ok(Some((id, score_only)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result() -> Value {
        json!({
            "id": "901",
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
        })
    }

    #[test]
    fn final_result_survives_stale_summary_and_recovers_details_on_retry() -> Result<()> {
        let mut db = Store::open(std::path::Path::new(":memory:"))?;
        let row = result();
        let game = archive::parse("ned.cup", &row)?.game;
        let mut stale = row.clone();
        stale["competitions"][0]["status"]["type"] = json!({"state": "in", "completed": false});
        stale["competitions"][0]["competitors"][1]["score"] = "1".into();
        let mut calls = vec![];
        let first = save(
            &mut db,
            &game,
            row.clone(),
            || false,
            |code, _| {
                calls.push(code.to_owned());
                if code == "all" {
                    anyhow::bail!("missing")
                }
                Ok(json!({"header": stale, "gameInfo": {"attendance": 100}}))
            },
        )?;
        assert_eq!(first, Some((game.id.clone(), true)));
        assert_eq!(calls, ["ned.cup", "all"]);
        let saved = db.load(&game.id)?;
        assert!(saved.game.finished && saved.attendance.is_empty());
        assert!(saved.checked_at.is_none());
        assert_eq!((saved.game.home_score, saved.game.away_score), (0, 3));
        assert!(!db.complete(&game)?);
        let updated = save(
            &mut db,
            &game,
            row.clone(),
            || false,
            |code, _| {
                if code != "all" {
                    anyhow::bail!("unavailable")
                }
                Ok(json!({
                    "header": row,
                    "gameInfo": {"attendance": 4567},
                    "rosters": [{"team": {"id": "142"}}],
                    "boxscore": {"teams": []},
                    "commentary": [{"text": "Full time"}]
                }))
            },
        )?;
        assert_eq!(updated, Some((game.id.clone(), false)));
        assert_eq!(db.load(&game.id)?.attendance, "4567");
        assert!(db.load(&game.id)?.checked_at.is_some());
        assert!(!db.complete(&game)?);
        let complete = save(
            &mut db,
            &game,
            row.clone(),
            || false,
            |_, _| {
                Ok(json!({
                    "header": row,
                    "rosters": [
                        {
                            "team": {"id": "142"},
                            "roster": [
                                {"athlete": {"id": 12, "displayName": "West"}, "starter": true}
                            ]
                        },
                        {
                            "team": {"id": "9987"},
                            "roster": [
                                {"athlete": {"id": 11, "displayName": "Lee"}, "starter": true}
                            ]
                        }
                    ],
                    "boxscore": {
                        "teams": [
                            {
                                "team": {"id": "142"},
                                "statistics": [{"name": "shots", "displayValue": "2"}]
                            },
                            {
                                "team": {"id": "9987"},
                                "statistics": [{"name": "shots", "displayValue": "1"}]
                            }
                        ]
                    }
                }))
            },
        )?;
        assert_eq!(complete, Some((game.id.clone(), false)));
        assert!(db.complete(&game)?);
        assert!(save(&mut db, &game, row.clone(), || false, |_, _| unreachable!())?.is_none());
        let mut corrected = row.clone();
        corrected["competitions"][0]["competitors"][1]["score"] = "4".into();
        let final_game = archive::parse("ned.cup", &corrected)?.game;
        db.put("ned.cup", corrected.clone(), None)?;
        assert!(!db.complete(&final_game)?);
        assert_eq!(
            save(
                &mut db,
                &final_game,
                corrected.clone(),
                || false,
                |_, _| { Ok(json!({"header": corrected})) }
            )?,
            Some((game.id.clone(), false))
        );
        assert!(db.complete(&final_game)?);
        Ok(())
    }

    #[test]
    fn cancellation_during_summary_prevents_retry_and_write() -> Result<()> {
        let mut db = Store::open(std::path::Path::new(":memory:"))?;
        let game = archive::parse("ned.cup", &result())?.game;
        let stop = std::cell::Cell::new(false);
        save(
            &mut db,
            &game,
            result(),
            || stop.get(),
            |code, _| {
                assert_ne!(code, "all");
                stop.set(true);
                anyhow::bail!("cancelled")
            },
        )?;
        assert!(db.list()?.is_empty());
        Ok(())
    }
}
