use crate::football::feed::Target;
use anyhow::{Context, Result, ensure};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use pixel_football::{
    archive::{self, Match},
    live::{Fixture, LEAGUES},
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, limits::Limit, params};
use serde_json::Value;
use std::{
    io::{Read, Write},
    path::Path,
    time::Duration,
};

const MAX: u64 = 16 * 1024 * 1024;

mod rosters;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug)]
pub(super) struct Row {
    pub id: String,
    pub league: String,
    pub date: String,
    pub teams: String,
    pub title: String,
    pub clubs: [(String, String); 2],
    pub phase: &'static str,
}

pub(super) struct Store(Connection);
pub(super) type LoadedReport = (Match, Option<std::sync::Arc<String>>);

fn decode(bytes: &[u8]) -> Result<Value> {
    let mut buffer = Vec::new();
    ZlibDecoder::new(bytes)
        .take(MAX + 1)
        .read_to_end(&mut buffer)?;
    ensure!(buffer.len() as u64 <= MAX, "Match data exceeds 16 MiB");
    Ok(serde_json::from_slice(&buffer)?)
}

pub(super) fn league(value: &Value, fallback: &str) -> String {
    [
        value["competition"].as_str(),
        value["header"]["league"]["slug"].as_str(),
        value["leagues"][0]["slug"].as_str(),
        Some(fallback),
    ]
    .into_iter()
    .flatten()
    .find(|code| LEAGUES.iter().any(|(key, _)| key == code))
    .unwrap_or("all")
    .to_owned()
}

fn merge(old: &mut Value, new: Value) {
    let (Some(map), Value::Object(fields)) = (old.as_object_mut(), new) else {
        return;
    };
    for (key, value) in fields {
        if value.is_null()
            || value.as_str() == Some("")
            || value.as_array().is_some_and(Vec::is_empty)
        {
            continue;
        }
        if value.is_object() && map.get(&key).is_some_and(Value::is_object) {
            merge(&mut map[&key], value);
        } else {
            map.insert(key, value);
        }
    }
}

fn level(m: &Match) -> u8 {
    if m.game.finished {
        2
    } else {
        u8::from(m.game.live)
    }
}

struct Listing {
    clubs: [(String, String); 2],
    phase: &'static str,
}

impl Listing {
    fn new(game: &Fixture, data: &Value) -> Self {
        let phase = if game.finished {
            "final"
        } else if matches!(
            game.status.as_str(),
            "STATUS_HALFTIME" | "STATUS_END_OF_PERIOD"
        ) {
            "half"
        } else if game.live {
            "live"
        } else {
            // Fixture retains the status name, but a delayed kickoff can still have state "pre".
            let event = [&data["scoreboard"], &data["header"], data]
                .into_iter()
                .find(|row| row["competitions"][0].is_object())
                .unwrap_or(data);
            let kind = if event["status"]["type"].is_object() {
                &event["status"]["type"]
            } else {
                &event["competitions"][0]["status"]["type"]
            };
            if kind["state"] == "pre" {
                "pre"
            } else {
                "unknown"
            }
        };
        Self {
            clubs: [
                (game.home_id.clone(), game.home_name.clone()),
                (game.away_id.clone(), game.away_name.clone()),
            ],
            phase,
        }
    }

    fn save(&self, db: &Connection, id: &str) -> rusqlite::Result<()> {
        let [(home_id, home), (away_id, away)] = &self.clubs;
        db.execute(
            "INSERT INTO game_listing(id,home_id,home,away_id,away,phase) VALUES(?1,?2,?3,?4,?5,?6)",
            params![id, home_id, home, away_id, away, self.phase],
        )?;
        Ok(())
    }

    fn backfill(db: &Connection) -> rusqlite::Result<()> {
        let mut query = db.prepare(
            "SELECT id,league,payload FROM games
             WHERE NOT EXISTS (SELECT 1 FROM game_listing WHERE id=games.id)",
        )?;
        let missing = query.query_map([], |r| {
            let id: String = r.get(0)?;
            let league: String = r.get(1)?;
            let listing = r.get_ref(2)?.as_blob().ok().and_then(|bytes| {
                let data = decode(bytes).ok()?;
                let game = archive::parse(&league, &data).ok()?.game;
                (game.id == id).then(|| Self::new(&game, &data))
            });
            Ok((
                id,
                listing.unwrap_or_else(|| Self {
                    clubs: Default::default(),
                    phase: "unknown",
                }),
            ))
        })?;
        for (id, listing) in missing.collect::<rusqlite::Result<Vec<_>>>()? {
            listing.save(db, &id)?;
        }
        Ok(())
    }
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(3))?;
        // Keep payloads in place and invalidate derived fields even when an older Studio writes.
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS games (
                id TEXT PRIMARY KEY, league TEXT NOT NULL, kickoff INTEGER NOT NULL,
                teams TEXT NOT NULL, title TEXT NOT NULL, payload BLOB NOT NULL
            );
            CREATE TABLE IF NOT EXISTS game_listing (
                id TEXT PRIMARY KEY, home_id TEXT NOT NULL, home TEXT NOT NULL,
                away_id TEXT NOT NULL, away TEXT NOT NULL, phase TEXT NOT NULL
            );
            CREATE TRIGGER IF NOT EXISTS games_insert AFTER INSERT ON games BEGIN
                DELETE FROM game_listing WHERE id=NEW.id;
            END;
            CREATE TRIGGER IF NOT EXISTS games_update AFTER UPDATE OF id,league,payload ON games BEGIN
                DELETE FROM game_listing WHERE id=OLD.id OR id=NEW.id;
            END;
            CREATE TRIGGER IF NOT EXISTS games_delete AFTER DELETE ON games BEGIN
                DELETE FROM game_listing WHERE id=OLD.id;
            END;",
        )?;
        Ok(Self(db))
    }

    pub fn list(&self) -> Result<Vec<Row>> {
        let tx = self.0.unchecked_transaction()?;
        Listing::backfill(&tx)?;
        let mut query = tx.prepare(
            "SELECT id,league,kickoff,teams,title,home_id,home,away_id,away,phase
             FROM games JOIN game_listing USING(id) ORDER BY kickoff DESC,id DESC",
        )?;
        let rows = query.query_map([], |r| {
            let date = chrono::DateTime::from_timestamp(r.get(2)?, 0)
                .map(|t| {
                    t.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            let phase = r.get_ref(9)?.as_str()?;
            Ok(Row {
                id: r.get(0)?,
                league: r.get(1)?,
                date,
                teams: r.get(3)?,
                title: r.get(4)?,
                clubs: [(r.get(5)?, r.get(6)?), (r.get(7)?, r.get(8)?)],
                phase: ["pre", "live", "half", "final"]
                    .into_iter()
                    .find(|&key| key == phase)
                    .unwrap_or("unknown"),
            })
        })?;
        let rows = rows.collect::<rusqlite::Result<_>>()?;
        drop(query);
        tx.commit()?;
        Ok(rows)
    }

    fn raw(db: &Connection, id: &str) -> Result<Option<(String, Value)>> {
        let row = db
            .query_row("SELECT league,payload FROM games WHERE id=?1", [id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .optional()?;
        row.map(|(code, bytes)| Ok((code, decode(&bytes)?)))
            .transpose()
    }

    fn read(&self, id: &str) -> Result<(Match, Value)> {
        let (league, value) = Self::raw(&self.0, id)?.context("Unknown match")?;
        let data = archive::parse(&league, &value)?;
        ensure!(
            data.game.id == id,
            "Stored match ID differs from its report"
        );
        Ok((data, value))
    }

    #[cfg(test)]
    pub fn load(&self, id: &str) -> Result<Match> {
        Ok(self.read(id)?.0)
    }

    pub fn load_report(&self, id: &str) -> Result<LoadedReport> {
        let (data, value) = self.read(id)?;
        Ok((data, archive::snapshot(&value)))
    }

    pub fn complete(&self, game: &Fixture) -> Result<bool> {
        let Some((league, data)) = Self::raw(&self.0, &game.id)? else {
            return Ok(false);
        };
        let report = archive::parse(&league, &data)?;
        let previous = &report.game;
        Ok(previous.id == game.id
            && previous.finished
            && previous.home_id == game.home_id
            && previous.away_id == game.away_id
            && previous.home_score == game.home_score
            && previous.away_score == game.away_score
            && archive::confirms_final(&data, game)
            && report.has_lineup(false)
            && report.has_lineup(true)
            && report.teams_with_stats() == 2
            && (report.has_plays(&data["keyEvents"]) || report.has_plays(&data["commentary"])))
    }

    pub fn put(&mut self, code: &str, mut data: Value, expected: Option<&str>) -> Result<String> {
        if data["competitions"][0].is_object()
            && !data["header"]["competitions"][0].is_object()
            && !data["scoreboard"]["competitions"][0].is_object()
        {
            data = serde_json::json!({"scoreboard": data});
        }
        let mut m = archive::parse(code, &data)?;
        let id = m.game.id.clone();
        ensure!(expected.is_none_or(|v| id == v), "Unexpected match ID");
        let mut league = code.to_owned();
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if let Some((old_code, mut previous)) = Self::raw(&tx, &id)? {
            let saved = archive::parse(&old_code, &previous)?;
            ensure!(
                saved.game.id == id,
                "Stored match ID differs from its report"
            );
            ensure!(
                saved.game.home_id == m.game.home_id && saved.game.away_id == m.game.away_id,
                "Match teams changed"
            );
            if level(&saved) > level(&m) {
                return Ok(id);
            }
            if saved.game.live
                && m.game.live
                && let (Some(old), Some(new)) = (
                    previous["studio_checked_at"].as_str(),
                    data["studio_checked_at"].as_str(),
                )
                && let (Ok(old), Ok(new)) = (
                    chrono::DateTime::parse_from_rfc3339(old),
                    chrono::DateTime::parse_from_rfc3339(new),
                )
                && old > new
            {
                return Ok(id);
            }
            if code == "all" {
                league = old_code;
            }
            let incoming = level(&m);
            archive::record_final_clock(&mut previous, &saved.game);
            for name in ["keyEvents", "commentary"] {
                if !m.has_plays(&data[name]) {
                    data.as_object_mut().unwrap().remove(name);
                }
            }
            let active = |v: &Value| {
                if v["scoreboard"]["competitions"][0].is_object() {
                    "scoreboard"
                } else {
                    "header"
                }
            };
            let old = &previous[active(&previous)]["competitions"][0];
            let key = active(&data);
            let new = &mut data[key]["competitions"][0];
            for name in ["details", "venue", "attendance", "officials"] {
                if (new[name].is_null()
                    || new[name].as_array().is_some_and(Vec::is_empty)
                    || (name == "details" && !m.has_plays(&new[name])))
                    && !old[name].is_null()
                {
                    new[name] = old[name].clone();
                }
            }
            if new["status"]["type"].is_object()
                && let Some(status) = previous
                    .pointer_mut(&format!("/{key}/competitions/0/status"))
                    .and_then(Value::as_object_mut)
            {
                status.remove("displayClock");
                status.remove("period");
            }
            // ESPN can move these fields between the event and its competition.
            if let Some(event) = previous[key].as_object_mut() {
                event.remove("date");
                event.remove("status");
            }
            if key == "header" {
                previous.as_object_mut().unwrap().remove("scoreboard");
            }
            rosters::refresh_stats(&mut previous, &saved.game, &mut data, &m.game);
            rosters::refresh(&mut previous, &saved.game, &mut data, &m.game);
            merge(&mut previous, data);
            data = previous;
            m = archive::parse(&league, &data)?;
            ensure!(
                m.game.id == id && level(&m) >= incoming,
                "Incomplete match update"
            );
        }
        let g = &m.game;
        let title = format!("{} {}-{} {}", g.home, g.home_score, g.away_score, g.away);
        let teams = format!(
            "{} {} {} {}",
            g.home_name, g.away_name, g.home_id, g.away_id
        );
        let bytes = serde_json::to_vec(&data)?;
        ensure!(bytes.len() as u64 <= MAX, "Match data exceeds 16 MiB");
        let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
        z.write_all(&bytes)?;
        let packed = z.finish()?;
        tx.execute(
            "INSERT OR REPLACE INTO games(id,league,kickoff,teams,title,payload) VALUES(?1,?2,?3,?4,?5,?6)",
            params![&id, league, g.kickoff_unix, teams, title, packed],
        )?;
        Listing::new(g, &data).save(&tx, &id)?;
        tx.commit()?;
        Ok(id)
    }
}

fn read_only(path: &Path) -> Result<Store> {
    let db = Store(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?);
    db.0.set_limit(Limit::SQLITE_LIMIT_LENGTH, (MAX + 65536) as i32)?;
    db.0.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
    Ok(db)
}

pub(in crate::football) fn visit_reports(
    path: &Path,
    mut visit: impl FnMut(Result<Match>) -> bool,
) -> Result<()> {
    if !path.try_exists()? {
        return Ok(());
    }
    let db = read_only(path)?;
    // Release the read lock before decoding so live saves can proceed.
    let mut keys = db.0.prepare(
        "SELECT CASE WHEN length(CAST(id AS BLOB)) <= 20 THEN id END FROM games LIMIT 100001",
    )?;
    let ids = keys
        .query_map([], |row| Ok(row.get::<_, String>(0).ok()))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ensure!(ids.len() <= 100_000, "Too many saved matches");
    for id in ids {
        let report = id
            .context("Invalid match ID")
            .and_then(|id| db.read(&id).map(|p| p.0));
        if !visit(report) {
            break;
        }
    }
    Ok(())
}

pub(super) fn latest_lineup(path: &Path, target: &Target) -> Result<Option<Match>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    let db = read_only(path)?;
    let (sql, key) = match target {
        Target::Match { id, .. } => ("SELECT id FROM games WHERE id=?1", id),
        Target::Club { id, .. } if db.0.table_exists(None, "game_listing")? => (
            "SELECT games.id FROM games LEFT JOIN game_listing USING(id)
             WHERE home_id=?1 OR away_id=?1 OR game_listing.id IS NULL
             ORDER BY kickoff DESC, games.id DESC",
            id,
        ),
        Target::Club { id, .. } => (
            "SELECT id FROM games WHERE ?1<>'' ORDER BY kickoff DESC,id DESC",
            id,
        ),
    };
    let mut query = db.0.prepare(sql)?;
    let mut rows = query.query([key])?;
    while let Some(row) = rows.next()? {
        let Ok((m, _)) = db.read(row.get_ref(0)?.as_str()?) else {
            continue;
        };
        if matches!(target, Target::Club { .. }) && key != &m.game.home_id && key != &m.game.away_id
        {
            continue;
        }
        if m.players.iter().any(|p| p.starter)
            || m.formations.iter().any(|s| (1..=15).contains(&s.len()))
        {
            return Ok(Some(m));
        }
    }
    Ok(None)
}

#[test]
fn lineup_rehearsal_reads_latest_usable_match_without_creating_or_backfilling() -> Result<()> {
    use serde_json::json;
    let root = tempfile::tempdir()?;
    let path = root.path().join("matches.sqlite3");
    let club = Target::main_club();
    assert!(latest_lineup(&path, &club)?.is_none());
    assert!(!path.exists());
    let mut db = Store::open(&path)?;
    for (id, day, away, formation, starter) in [
        ("59", 1, "142", "4-4-2", true),
        ("51", 2, "142", "", true),
        ("52", 3, "142", "", false),
        ("53", 4, "1142", "4-3-3", true),
    ] {
        let payload = json!({
            "header": {"id": id, "competitions": [{
                "date": format!("2026-03-0{day}T18:00Z"),
                "status": {"type": {"state": "pre"}},
                "competitors": [
                    {"homeAway": "home", "team": {"id": "15", "displayName": "Home"}},
                    {"homeAway": "away", "team": {"id": away, "displayName": "Away"}}
                ]
            }]},
            "rosters": [{"team": {"id": away}, "formation": formation, "roster": [
                {"starter": starter, "athlete": {"id": "1", "displayName": "Lee"}}
            ]}]
        });
        db.put("ned.1", payload, None)?;
    }
    db.0.execute_batch(
        "DELETE FROM game_listing WHERE id IN ('51','53');
         INSERT INTO games VALUES('54','all',2000000000,'Broken','Broken',x'0000');",
    )?;
    drop(db);
    let original = std::fs::read(&path)?;
    let saved = latest_lineup(&path, &club)?.unwrap();
    assert_eq!(saved.game.id, "51");
    assert!(saved.has_lineup(true));
    let exact = |id: &str| Target::Match {
        league: "ned.1".into(),
        id: id.into(),
        name: "Match".into(),
        date: "20260301".into(),
    };
    assert_eq!(
        latest_lineup(&path, &exact("59"))?.unwrap().formations[1],
        "4-4-2"
    );
    assert!(latest_lineup(&path, &exact("52"))?.is_none());
    assert_eq!(std::fs::read(&path)?, original);
    Ok(())
}

pub(super) fn import_json(path: &Path) -> Result<Value> {
    let mut data = Vec::new();
    std::fs::File::open(path)?
        .take(MAX + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= MAX, "Match data exceeds 16 MiB");
    Ok(serde_json::from_slice(
        data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&data),
    )?)
}

pub(super) fn python(
    path: &Path,
    mut row: impl FnMut(Result<(String, Value)>) -> bool,
) -> Result<()> {
    let source = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    source.set_limit(Limit::SQLITE_LIMIT_LENGTH, (MAX + 65536) as i32)?;
    source.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
    let has_matches: bool = source.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM sqlite_master
             WHERE type = 'table' AND name = 'matches' AND sql LIKE 'CREATE TABLE%'
        )",
        [],
        |row| row.get(0),
    )?;
    ensure!(has_matches, "No Python match library found");
    let mut query = source.prepare("SELECT id,payload FROM matches")?;
    let mut rows = query.query([])?;
    while let Some(r) = rows.next()? {
        let read =
            || -> Result<_> { Ok((r.get::<_, String>(0)?, decode(r.get_ref(1)?.as_blob()?)?)) };
        if !row(read()) {
            break;
        }
    }
    Ok(())
}
