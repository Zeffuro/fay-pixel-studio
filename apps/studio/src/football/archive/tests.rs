use super::{
    jobs::{Progress, Task, run_task},
    replay::{self, Mode, Options},
    store::{self, Store},
};
use anyhow::Result;
use pixel_core::{Canvas, Registry};
use pixel_football::archive::{Event, Kind, Match};
use pixel_show::Project;
use serde_json::{Value, json};

mod recording;

fn payload() -> Value {
    json!({"header": {"id": "15", "competitions": [{
        "date": "2026-03-16T17:45Z",
        "status": {"type": {"name": "STATUS_FULL_TIME", "state": "post", "completed": true}},
        "competitors": [
            {"homeAway": "away", "team": {"id": "20", "shortDisplayName": "Away"}, "score": "0"},
            {"homeAway": "home", "team": {"id": "10", "displayName": "Home"}, "score": "1"}
        ]
    }]}, "gameInfo": {"venue": {"fullName": "The park"}}})
}

pub(in crate::football) fn history_fixture(path: &std::path::Path) -> Result<()> {
    let mut store = Store::open(path)?;
    for (id, day, away, name, shots) in [
        ("12", 8, true, "Alex", 3),
        ("99", 2, false, "Álex Silva", 1),
    ] {
        let mut data = payload();
        data["header"]["id"] = json!(id);
        data["header"]["competitions"][0]["date"] = json!(format!("2026-03-0{day}T08:00Z"));
        data["rosters"] = json!([
            {"team": {"id": if away { 20 } else { 10 }}, "roster": [
                {"athlete":{"id":7,"displayName":name}, "jersey":"8", "starter":away,
                 "stats":[{"name":"Shots","value":shots}]}
            ]},
            {"team":{"id": if away { 10 } else { 20 }}, "roster": [
                {"athlete":{"id":71,"displayName":"Alex"},"jersey":"12","starter":true}
            ]}
        ]);
        store.put("ned.1", data, None)?;
    }
    store.put("ned.1", payload(), None)?;
    drop(store);
    rusqlite::Connection::open(path)?.execute_batch(
        "DELETE FROM game_listing;
         INSERT INTO games VALUES ('14','all',0,'Bad','Bad',x'00');
         INSERT INTO games SELECT '13',league,kickoff,teams,title,payload FROM games WHERE id='12';"
    )?;
    Ok(())
}

#[test]
fn saved_inspector_uses_the_selected_merged_report_without_inventing_a_check_date() -> Result<()> {
    let mut db = Store::open(std::path::Path::new(":memory:"))?;
    let mut data = payload();
    data["gameInfo"] = json!({"venue": {"address": {"city": "Rotterdam"}}});
    db.put("ned.1", data, None)?;
    let (first, _) = db.load_report("15")?;
    assert!(first.checked_at.is_none());
    let mut changed = payload();
    changed["gameInfo"] = json!({"attendance": 12500});
    changed["studio_checked_at"] = json!("17-12-2026 08:15");
    db.put("ned.1", changed, Some("15"))?;
    let result = run_task(Task::Load("15".into()), &mut db, &Progress::default())?;
    let (report, snapshot) = result.selection.unwrap();
    let inspected: Value = serde_json::from_str(&snapshot.unwrap())?;
    assert_eq!(
        inspected["gameInfo"]["venue"]["address"]["city"],
        "Rotterdam"
    );
    assert_eq!(inspected["gameInfo"]["attendance"], 12500);
    assert_eq!(
        report.checked_at.unwrap().to_string(),
        "2026-12-17 08:15:00"
    );
    assert_eq!(report.city, "Rotterdam");
    Ok(())
}

#[test]
fn automatic_results_only_replace_an_open_report_for_the_same_game() -> Result<()> {
    let ctx = eframe::egui::Context::default();
    let mut lib = super::Library::default();
    let report = pixel_football::archive::parse("ned.1", &payload())?;
    let mut earlier = report.clone();
    earlier.game.finished = false;
    earlier.game.home_score = 0;
    let mut unrelated = report.clone();
    unrelated.game.id = "16".into();
    lib.select_report(unrelated.clone(), None, true, &ctx);
    assert!(lib.viewer.is_none());
    lib.select_report(earlier, None, false, &ctx);
    lib.select_report(unrelated, None, true, &ctx);
    let viewer = lib.viewer.as_ref().unwrap();
    assert_eq!(viewer.data.game.id, "15");
    assert!(!viewer.data.game.finished);
    lib.select_report(report, None, true, &ctx);
    let viewer = lib.viewer.as_ref().unwrap();
    assert!(viewer.data.game.finished);
    assert_eq!(viewer.data.game.home_score, 1);
    Ok(())
}

#[test]
fn import_is_read_only_and_an_incomplete_refresh_preserves_the_report() -> Result<()> {
    use std::io::Write;
    let folder = tempfile::tempdir()?;
    let python = folder.path().join("matches.sqlite3");
    let source = rusqlite::Connection::open(&python)?;
    source.execute_batch(
        "CREATE TABLE matches(id TEXT PRIMARY KEY,payload BLOB);INSERT INTO matches VALUES ('12',x'0000');",
    )?;
    let mut blob = flate2::write::ZlibEncoder::new(vec![], Default::default());
    blob.write_all(&serde_json::to_vec(&payload())?)?;
    source.execute("INSERT INTO matches VALUES ('15',?)", [blob.finish()?])?;
    drop(source);
    let original = std::fs::read(&python)?;
    let mut db = Store::open(&folder.path().join("studio.db"))?;
    let result = run_task(
        Task::Import(vec![python.clone()]),
        &mut db,
        &Progress::default(),
    )?;
    assert_eq!(std::fs::read(&python)?, original);
    assert_eq!(result.saved, 1);
    assert!(result.issue.is_some());
    let mut update = payload();
    update["gameInfo"] = json!({"attendance": 1200});
    db.put("ned.1", update.clone(), Some("15"))?;
    let report = db.load("15")?;
    assert_eq!(report.venue, "The park");
    assert_eq!(report.attendance, "1200");
    assert!(db.put("ned.1", update.clone(), Some("44")).is_err());
    update["header"]["competitions"][0]["competitors"][1]["team"]["id"] = json!("42");
    assert!(db.put("ned.1", update, None).is_err());
    assert_eq!(db.list()?.len(), 1);
    Ok(())
}

#[test]
fn bare_result_replaces_a_live_header_and_keeps_details_on_summary_refresh() -> Result<()> {
    let mut db = Store::open(std::path::Path::new(":memory:"))?;
    let mut live = payload();
    live["header"]["competitions"][0]["status"]["type"] =
        json!({"name": "STATUS_IN_PROGRESS", "state": "in", "completed": false});
    db.put("ned.1", live.clone(), None)?;
    let mut result = payload()["header"].clone();
    result["competitions"][0]["details"] =
        json!([{"type": {"type": "goal"}, "clock": {"displayValue": "15'"}, "team": {"id": "10"}}]);
    db.put("ned.1", result, None)?;
    assert!(db.load("15")?.game.finished);
    db.put("ned.1", payload(), None)?;
    db.put("ned.1", live, None)?;
    let saved = db.load("15")?;
    assert!(saved.game.finished);
    assert!(saved.events.iter().any(|e| e.kind == Kind::Goal));
    Ok(())
}

#[test]
fn replay_filters_events_and_preserves_playback_selection_on_save() -> Result<()> {
    let mut m = pixel_football::archive::parse("ned.1", &payload())?;
    m.events = vec![
        Event {
            kind: Kind::Yellow,
            player: "Lee".into(),
            ..Default::default()
        },
        Event {
            kind: Kind::Goal,
            player: "Kim".into(),
            score: Some([1, 0]),
            ..Default::default()
        },
    ];
    let o = Options {
        mode: Mode::Events,
        hidden: ["yellow"].into(),
        speed: 200,
        ..Default::default()
    };
    let cues = o.build(&m);
    assert_eq!(cues.len(), 4);
    assert!(cues[1].scene.name.contains("Kim"));
    assert_eq!(cues[1].duration_ms, 1800);
    assert_eq!(cues[2].scene.layers[0].settings["home_score"], 1);
    let mut doc = Project::default();
    doc.playlists.insert("Game".into(), Default::default());
    assert!(replay::append(&mut doc, "Missing", &cues).is_err());
    assert!(doc.scenes.is_empty());
    replay::append(&mut doc, "Game", &cues)?;
    let root = tempfile::tempdir()?;
    let file = root.path().join("test.json");
    doc.save(&file)?;
    let restored = Project::load(&file)?;
    assert_eq!(restored.selected, "Main");
    assert_eq!(restored.playlists["Game"].items.len(), 4);
    assert_eq!(restored.scenes, doc.scenes);
    let mut registry = Registry::default();
    pixel_football::register(&mut registry)?;
    let (_, banners) = verify_cards(&registry, &m)?;
    assert!(banners > 0);
    Ok(())
}

#[test]
fn player_reports_and_cards_agree_on_assists_and_ambiguous_names() {
    use pixel_football::archive::Player;
    let players = ["Jay", "Jay", "Kai"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| Player {
            id: i.to_string(),
            name: name.into(),
            ..Default::default()
        })
        .collect();
    let mut m = Match {
        players,
        ..Default::default()
    };
    m.events.push(Event {
        kind: Kind::Goal,
        player: "Jay".into(),
        assist: "Kai".into(),
        score: Some([1, 0]),
        ..Default::default()
    });
    let report = |m: &Match, player| {
        Options {
            mode: Mode::Player,
            player,
            ..Default::default()
        }
        .build(m)
    };
    assert_eq!(report(&m, 0).len(), 1);
    assert_eq!(report(&m, 1).len(), 1);
    let helper = report(&m, 2);
    assert_eq!(helper.len(), 2);
    let cards = &helper[1].scene.layers[0].settings["cards"];
    assert_eq!(cards[0]["player_id"], "");
    assert_eq!(cards[1]["player_id"], "2");
    m.events[0].player_id = "1".into();
    m.events[0].second_id = "0".into();
    m.events[0].second = "Jay".into();
    let named = report(&m, 1);
    assert_eq!(named.len(), 2);
    let cards = &named[1].scene.layers[0].settings["cards"];
    assert_eq!(cards[0]["player_id"], "1");
    assert_eq!(cards[1]["player_id"], "0");
    assert_eq!(report(&m, 2).len(), 1);
}

fn verify_cards(registry: &Registry, m: &Match) -> Result<(usize, usize)> {
    verify_cards_at_size(registry, m, (64, 16))
}

fn verify_cards_at_size(
    registry: &Registry,
    m: &Match,
    size: (u32, u32),
) -> Result<(usize, usize)> {
    let build = |mut options: Options| {
        options.presentation.size = Some(size);
        options.build(m)
    };
    let mut count = 0;
    let mut banners = 0;
    for mode in [
        Mode::Highlights,
        Mode::Summary,
        Mode::Events,
        Mode::Board,
        Mode::Lineups,
        Mode::Player,
        Mode::One,
    ] {
        let mut cues = build(Options {
            mode,
            ..Default::default()
        });
        if mode == Mode::Lineups {
            for away in [false, true] {
                for roster in [
                    replay::Roster::Complete,
                    replay::Roster::Formations,
                    replay::Roster::Starters,
                ] {
                    let subset = build(Options {
                        mode,
                        away: Some(away),
                        roster,
                        ..Default::default()
                    });
                    let expected = cues.iter().filter(|clip| {
                        let card = &clip.scene.layers[0].settings;
                        card["away"] == away
                            && match roster {
                                replay::Roster::Complete => true,
                                replay::Roster::Formations => card["cards"][0]["role"] == "info",
                                replay::Roster::Starters => card["cards"][0]["role"] == "player",
                            }
                    });
                    assert!(
                        expected
                            .map(|c| &c.scene)
                            .eq(subset.iter().map(|c| &c.scene)),
                        "{}",
                        m.game.id
                    );
                }
            }
        }
        if matches!(
            mode,
            Mode::Events | Mode::Summary | Mode::One | Mode::Lineups
        ) {
            for kind in ["Ticker", "Both", "Ticker,panel_banner:true"] {
                let presentation = ron::from_str(&format!("(mode:{kind})"))?;
                cues.extend(build(Options {
                    mode,
                    presentation,
                    ..Default::default()
                }));
            }
        }
        if mode == Mode::Summary {
            let presentation = ron::from_str("(mode:Both,all_stats:true)")?;
            let mut report = build(Options {
                mode,
                presentation,
                ..Default::default()
            });
            report.remove(0);
            replay::fit_live_report(&mut report);
            assert!(
                report.len() <= pixel_show::playback::MAX_REPORT_CARDS,
                "{}",
                m.game.id
            );
            assert!(
                report.iter().map(|cue| cue.duration_ms).sum::<u64>()
                    <= pixel_show::playback::MAX_REPORT_MS
            );
            cues.extend(report);
        }
        if mode == Mode::Highlights {
            assert!(cues.iter().map(|c| c.duration_ms).sum::<u64>() <= 29000);
        }
        for cue in cues {
            assert!(cue.slot.is_none());
            let mut canvas = Canvas::default();
            let source = cue.scene.prepare(registry, size)?;
            source.render(cue.duration_ms / 2, &mut canvas);
            assert!(
                canvas.rgb.iter().any(|&p| p != [0; 3]),
                "{}",
                cue.scene.name
            );
            if let Some(text) = source.native_text().filter(|t| t.has_images()) {
                assert_eq!(source.suggested_duration_ms(), Some(cue.duration_ms));
                pixel_bk_light::text_packet(text)?;
                source.render(cue.duration_ms - 1, &mut canvas);
                assert!(canvas.rgb.iter().all(|p| *p == [0; 3]));
                banners += 1;
            }
            count += 1;
        }
    }
    Ok((count, banners))
}

#[test]
#[ignore = "Read-only check against an explicitly supplied Python library"]
fn verify_local_library() -> Result<()> {
    let path = std::path::PathBuf::from(std::env::var("FAY_TEST_ARCHIVE")?);
    let root = tempfile::tempdir()?;
    let mut db = Store::open(&root.path().join("test.sqlite3"))?;
    let mut n = 0;
    store::python(&path, |_| {
        n += 1;
        true
    })?;
    let result = run_task(Task::Import(vec![path]), &mut db, &Progress::default())?;
    assert!(result.issue.is_none(), "{:?}", result.issue);
    assert_eq!(result.rows.len(), n);
    let scratch = rusqlite::Connection::open(root.path().join("test.sqlite3"))?;
    assert_eq!(scratch.execute("DELETE FROM game_listing", [])?, n);
    let start = std::time::Instant::now();
    let indexed = db.list()?;
    let initial = start.elapsed();
    let start = std::time::Instant::now();
    let cached = db.list()?;
    println!(
        "{n} matches and listing durations {initial:?} initial, {:?} cached",
        start.elapsed()
    );
    assert_eq!(indexed.len(), n);
    assert_eq!(cached.len(), n);
    for ((a, b), c) in result.rows.iter().zip(&indexed).zip(&cached) {
        assert_eq!((&a.id, &a.clubs, a.phase), (&b.id, &b.clubs, b.phase));
        assert_eq!((&a.id, &a.clubs, a.phase), (&c.id, &c.clubs, c.phase));
    }
    let mut registry = Registry::default();
    pixel_football::register(&mut registry)?;
    let mut cards = 0;
    let mut banners = 0;
    let lang = crate::I18n::new(crate::i18n::Language::English);
    let mut events = 0;
    let mut links = 0;
    let mut checked = 0;
    let mut summaries = 0;
    let mut cities = 0;
    for row in result.rows {
        let (m, json) = db.load_report(&row.id)?;
        let raw: serde_json::Value = serde_json::from_str(&json.expect("Missing archive JSON"))?;
        assert_eq!(
            m.checked_at.is_some(),
            raw["studio_checked_at"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty()),
            "{}",
            row.id
        );
        checked += usize::from(m.checked_at.is_some());
        summaries += usize::from(m.has_summary);
        cities += usize::from(!m.city.is_empty());
        assert_eq!(
            &row.clubs[0],
            &(m.game.home_id.clone(), m.game.home_name.clone())
        );
        assert_eq!(
            &row.clubs[1],
            &(m.game.away_id.clone(), m.game.away_name.clone())
        );
        assert_eq!(row.phase == "final", m.game.finished);
        for e in &m.events {
            let category = crate::football::feed::symbols::replay_category(&m, e);
            let item =
                crate::football::rows::EventRow::new(&lang, &m.game, &m.players, e, category);
            assert!(!item.caption.trim().is_empty());
            assert!(item.players[0].is_none() || item.players[0] != item.players[1]);
            for (p, id) in item.players.into_iter().zip([&e.player_id, &e.second_id]) {
                if let Some(i) = p {
                    assert!(id.is_empty() || m.players[i].id == *id);
                    links += 1;
                }
            }
            events += 1;
        }
        let (steps, inline) = verify_cards(&registry, &m)?;
        cards += steps;
        banners += inline;
    }
    println!(
        "{n} matches and {cards} replay steps checked, including {banners} inline banners, {events} event rows and {links} player links, {checked} timestamps, {summaries} summaries, {cities} cities"
    );
    Ok(())
}
