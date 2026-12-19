use super::*;
use crate::football::archive::jobs::save_final;
use pixel_football::{archive, live::Summary};
use std::{fs, sync::Arc};

fn checkpoint(data: &Value) -> Result<Task> {
    let game = archive::parse("all", data)?.game;
    Ok(Task::Live(Arc::new(Summary {
        game,
        json: archive::snapshot(data),
        received_at: chrono::Utc::now(),
        ..Default::default()
    })))
}

#[test]
fn final_scoreboard_clock_survives_a_sparse_refresh_but_not_a_correction() -> Result<()> {
    let mut db = Store::open(std::path::Path::new(":memory:"))?;
    let mut data = payload();
    let mut row = data.clone();
    let status = &mut row["header"]["competitions"][0]["status"];
    status["period"] = json!(2);
    status["displayClock"] = json!("90'+5'");
    let game = archive::parse("ned.1", &row)?.game;
    assert!(save_final(&mut db, &game, data.clone())?.is_some());
    db.put("ned.1", data.clone(), Some("15"))?;
    let stored = db.load("15")?;
    assert_eq!(stored.game.whistle_time().unwrap().clock, "90+5'");
    assert_eq!(stored.timing[1].end_clock, "90+5'");
    data["header"]["competitions"][0]["competitors"][0]["score"] = json!("1");
    db.put("ned.1", data, Some("15"))?;
    assert!(db.load("15")?.game.whistle_time().is_none());
    Ok(())
}

#[test]
fn interim_reports_survive_lag_but_cannot_replace_the_final_score() -> Result<()> {
    let mut db = Store::open(std::path::Path::new(":memory:"))?;
    let p = Progress::default();
    let mut live = payload();
    live["header"]["competitions"][0]["status"]["type"] =
        json!({"state": "in", "name": "STATUS_IN_PROGRESS"});
    let result = run_task(checkpoint(&live)?, &mut db, &p)?;
    assert_eq!(result.rows[0].phase, "live");
    assert!(result.selection.is_none());
    assert!(db.load("15")?.checked_at.is_some());
    let stale = checkpoint(&live)?;
    let mut newer = live.clone();
    newer["header"]["competitions"][0]["competitors"][0]["score"] = json!("1");
    newer["studio_checked_at"] =
        json!((chrono::Utc::now() + chrono::Duration::seconds(1)).to_rfc3339());
    db.put("ned.1", newer, Some("15"))?;
    run_task(stale, &mut db, &p)?;
    assert_eq!(db.load("15")?.game.away_score, 1);
    let mut final_data = payload();
    final_data["header"]["competitions"][0]["competitors"][0]["score"] = json!("1");
    let game = archive::parse("ned.1", &final_data)?.game;
    assert!(save_final(&mut db, &game, live.clone())?.is_none());
    assert!(save_final(&mut db, &game, payload())?.is_none());
    assert!(db.load("15")?.game.live);
    assert!(save_final(&mut db, &game, final_data)?.is_some());
    run_task(checkpoint(&live)?, &mut db, &p)?;
    assert_eq!(db.load("15")?.game, game);
    Ok(())
}

#[test]
#[ignore = "Read-only replay of paired live scoreboards and match reports"]
fn verify_live_captures() -> Result<()> {
    let mut db = Store::open(std::path::Path::new(":memory:"))?;
    let root = std::path::PathBuf::from(std::env::var("FAY_TEST_LIVE")?);
    let mut paths = fs::read_dir(root)?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    paths.sort();
    let mut registry = Registry::default();
    pixel_football::register(&mut registry)?;
    let mut interim = 0;
    let mut waiting = 0;
    let mut finals = 0;
    for path in paths {
        let Some(prefix) = path
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .strip_suffix("-row.json")
        else {
            continue;
        };
        let row: Value = serde_json::from_slice(&fs::read(&path)?)?;
        let data: Value = serde_json::from_slice(&fs::read(
            path.with_file_name(format!("{prefix}-summary.json")),
        )?)?;
        let mut game = archive::parse("all", &row)?.game;
        game.league = archive::parse("all", &data)?.game.league;
        if game.finished {
            if save_final(&mut db, &game, data)?.is_none() {
                waiting += 1;
                continue;
            }
            finals += 1;
            let stored = db.load(&game.id)?;
            assert!(stored.game.finished && stored.checked_at.is_some());
            if let Some(time) = game.whistle_time() {
                assert_eq!(stored.game.whistle_time(), Some(time), "{}", game.id);
            }
            assert_eq!(stored.game.home_score, game.home_score);
            assert_eq!(stored.game.away_score, game.away_score);
            let (cards, banners) = verify_cards(&registry, &stored)?;
            let (square, native) = verify_cards_at_size(&registry, &stored, (32, 32))?;
            assert_eq!(native, 0);
            assert_eq!(square, cards);
            println!(
                "{} {cards} replay steps including {banners} native banners, {square} square steps",
                game.id
            );
        } else if game.live {
            let result = run_task(checkpoint(&data)?, &mut db, &Progress::default())?;
            assert!(result.issue.is_none(), "{:?}", result.issue);
            assert!(result.selection.is_none());
            let stored = db.load(&game.id)?;
            assert!(stored.game.live && stored.checked_at.is_some());
            assert_eq!(stored.game.id, game.id);
            assert_eq!(stored.game.league, game.league);
            interim += 1;
        }
    }
    println!("{interim} interim updates, {waiting} delayed summaries, {finals} finals");
    assert!(interim > 0 && finals > 0);
    assert_eq!(db.list()?.len(), finals);
    Ok(())
}
