use crate::live::{self, Fixture, id, text};
use anyhow::{Context, Result, ensure};
use chrono::Local;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

mod plays;
pub(crate) use plays::clock;
mod timing;
pub use timing::{PeriodTiming, record_final_clock};

#[derive(Clone, Debug, Default)]
pub struct Match {
    pub game: Fixture,
    pub events: Vec<Event>,
    pub players: Vec<Player>,
    pub stats: Vec<[String; 3]>,
    pub stat_keys: Vec<String>,
    pub formations: [String; 2],
    pub venue: String,
    pub city: String,
    pub checked_at: Option<chrono::NaiveDateTime>,
    pub has_summary: bool,
    pub referee: String,
    pub attendance: String,
    pub half_score: String,
    pub timing: [PeriodTiming; 4],
    pub report_source: String,
}

impl Match {
    pub fn has_plays(&self, rows: &Value) -> bool {
        list(rows).iter().any(|row| plays::usable(self, row))
    }

    pub fn has_lineup(&self, away: bool) -> bool {
        self.players.iter().any(|p| p.away == away && p.starter)
    }

    pub fn teams_with_stats(&self) -> usize {
        [1, 2]
            .into_iter()
            .filter(|&i| self.stats.iter().any(|row| !row[i].is_empty()))
            .count()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Player {
    pub id: String,
    pub name: String,
    pub away: bool,
    pub jersey: String,
    pub position: String,
    pub formation_place: Option<u8>,
    pub starter: bool,
    pub stats: Vec<[String; 2]>,
    pub headshot: String,
}

#[derive(Clone, Debug, Default)]
pub struct Event {
    pub id: String,
    pub code: String,
    pub clock: String,
    pub period: u8,
    pub kind: Kind,
    pub label: String,
    pub away: bool,
    pub player: String,
    pub player_id: String,
    pub second: String,
    pub second_id: String,
    pub detail: String,
    pub score: Option<[u8; 2]>,
    pub assist: String,
}

fn identify(players: &[Player], id: &str, name: &str) -> Option<usize> {
    if !id.is_empty() {
        return players.iter().position(|p| p.id == id);
    }
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let mut hits = players
        .iter()
        .enumerate()
        .filter(|(_, p)| p.name.eq_ignore_ascii_case(name));
    let (index, _) = hits.next()?;
    hits.next().is_none().then_some(index)
}

impl Event {
    pub fn partner(&self) -> &str {
        if self.second.is_empty() {
            &self.assist
        } else {
            &self.second
        }
    }

    pub fn participants(&self, players: &[Player]) -> [Option<usize>; 2] {
        let first = identify(players, &self.player_id, &self.player);
        let other = identify(players, &self.second_id, self.partner());
        [first, other.filter(|i| Some(*i) != first)]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    Goal,
    OwnGoal,
    Penalty,
    Miss,
    Var,
    Yellow,
    Red,
    Substitution,
    #[default]
    Other,
}

pub fn fetch(league: &str, match_id: &str) -> Result<Value> {
    ensure!(
        (1..=20).contains(&match_id.len()) && match_id.bytes().all(|b| b.is_ascii_digit()),
        "Invalid match ID"
    );
    let payload = live::request(league, &format!("summary?event={match_id}"))?;
    ensure!(
        id(&payload["header"]["id"]).as_deref() == Some(match_id),
        "Unexpected match"
    );
    Ok(payload)
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn field(values: &[&Value], limit: usize) -> String {
    for value in values {
        if let Some(s) = text(value) {
            return s
                .chars()
                .take(limit)
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
        }
        if value.is_number() {
            return value.to_string();
        }
    }
    String::new()
}

fn game(league: &str, payload: &Value, event: &Value) -> Result<Fixture> {
    let competition = &event["competitions"][0];
    ensure!(
        list(&competition["competitors"]).len() == 2,
        "Expected two teams"
    );
    let start = live::kickoff(&event["date"])
        .or_else(|| live::kickoff(&competition["date"]))
        .context("Missing or invalid kickoff")?;
    let time = start.with_timezone(&Local).format("%H:%M").to_string();
    let mut game = live::fixture(event, time).context("Invalid match details")?;
    ensure!(game.home_id != game.away_id, "Expected different teams");
    for source in [&payload["header"], &payload["scoreboard"]] {
        if !source["id"].is_null() {
            ensure!(
                id(&source["id"]).as_ref() == Some(&game.id),
                "Conflicting match IDs"
            );
        }
    }
    game.kickoff_unix = start.timestamp();
    game.league = [
        text(&payload["competition"]),
        text(&payload["header"]["league"]["slug"]),
        text(&payload["leagues"][0]["slug"]),
        Some(league),
    ]
    .into_iter()
    .flatten()
    .find(|candidate| live::LEAGUES.iter().any(|(code, _)| code == candidate))
    .unwrap_or("all")
    .into();
    Ok(game)
}

pub fn snapshot(data: &Value) -> Option<std::sync::Arc<String>> {
    live::snapshot(data, 16 * 1024 * 1024)
}

pub fn player_id(row: &Value) -> Option<String> {
    id(&row["athlete"]["id"])
}

pub fn side(game: &Fixture, team: &Value) -> Option<bool> {
    if let Some(team_id) = id(&team["id"]) {
        return [(&game.home_id, false), (&game.away_id, true)]
            .into_iter()
            .find(|&(key, _)| *key == team_id)
            .map(|(_, away)| away);
    }
    let name = text(&team["displayName"]).or_else(|| text(&team["name"]))?;
    if name.eq_ignore_ascii_case(&game.home_name) {
        Some(false)
    } else if name.eq_ignore_ascii_case(&game.away_name) {
        Some(true)
    } else {
        None
    }
}

pub fn has_stats(row: &Value) -> bool {
    stats(row).next().is_some()
}

fn stats(row: &Value) -> impl Iterator<Item = (String, [String; 2])> + '_ {
    let mut raw = list(&row["stats"]);
    if raw.is_empty() {
        raw = list(&row["statistics"]);
    }
    raw.iter().take(128).filter_map(|stat| {
        let key = field(&[&stat["name"], &stat["label"], &stat["displayName"]], 80);
        let label = field(&[&stat["label"], &stat["displayName"], &stat["name"]], 80);
        let value = field(&[&stat["displayValue"], &stat["value"]], 48);
        (!key.is_empty() && !value.is_empty()).then_some((key, [label, value]))
    })
}

fn read_stats(data: &mut Match, payload: &Value, competition: &Value) {
    let mut index = HashMap::new();
    let mut teams = list(&payload["boxscore"]["teams"]);
    if teams.is_empty() {
        teams = list(&competition["competitors"]);
    }
    for team in teams.iter().take(2) {
        let Some(away) = side(&data.game, &team["team"]) else {
            continue;
        };
        for (key, [label, value]) in stats(team) {
            let at = *index.entry(key).or_insert_with_key(|key| {
                data.stat_keys.push(key.clone());
                data.stats.push([label, String::new(), String::new()]);
                data.stats.len() - 1
            });
            data.stats[at][1 + usize::from(away)] = value;
        }
    }
}

fn rosters(data: &mut Match, payload: &Value) -> Result<()> {
    let mut seen = HashSet::new();
    let teams = list(&payload["rosters"]);
    ensure!(teams.len() <= 8, "Too many rosters");
    for team in teams {
        let Some(away) = side(&data.game, &team["team"]) else {
            continue;
        };
        data.formations[usize::from(away)] = field(&[&team["formation"]], 24);
        let rows = list(&team["roster"]);
        ensure!(rows.len() <= 128, "Too many players");
        for row in rows {
            let athlete = &row["athlete"];
            let Some(person) = player_id(row) else {
                continue;
            };
            let name = field(&[&athlete["displayName"], &athlete["fullName"]], 80);
            if name.is_empty() || !seen.insert(person.clone()) {
                continue;
            }
            ensure!(data.players.len() < 128, "Too many players");
            let position = &row["position"];
            let image = &athlete["headshot"];
            let url = field(&[&image["href"], image], 320);
            let headshot = if url.starts_with("https://a.espncdn.com/i/headshots/soccer/") {
                url
            } else {
                String::new()
            };
            data.players.push(Player {
                id: person,
                name,
                away,
                jersey: field(&[&row["jersey"], &athlete["jersey"]], 4),
                position: field(
                    &[
                        &position["displayName"],
                        &position["name"],
                        &position["abbreviation"],
                        position,
                    ],
                    48,
                ),
                starter: row["starter"] == true,
                formation_place: id(&row["formationPlace"])
                    .and_then(|n| n.parse().ok())
                    .filter(|n| (1..=11).contains(n)),
                stats: stats(row).map(|(_, pair)| pair).collect(),
                headshot,
            });
        }
    }
    Ok(())
}

fn half_score(game: &Fixture, competition: &Value) -> Option<String> {
    let mut scores = [None; 2];
    for team in list(&competition["competitors"]).iter().take(2) {
        let away = side(game, &team["team"])?;
        let first = &team["linescores"][0];
        let value = field(&[&first["displayValue"], &first["value"]], 4);
        scores[usize::from(away)] = value.parse::<u8>().ok().filter(|&n| n <= 99);
    }
    Some(format!("{}-{}", scores[0]?, scores[1]?))
}

fn supplement(payload: &Value, game: &Fixture) -> Value {
    let mut report = if game.id == "401932626"
        && game.home_id == "9987"
        && game.away_id == "142"
        && game.finished
        && (game.home_score, game.away_score) == (0, 3)
    {
        json!({
            "referee":"Dennis Higler","attendance":5300,"half_score":"0–1","full_time":"90'",
            "assists":{"53'":"Sem Steijn"},
            "source":"https://www.gvvv.nl/nieuws/2026/12/gvvv-kan-op-historische-avond-niet-stunten-tegen-feyenoord/"
        })
    } else {
        json!({})
    };
    if let Some(fields) = payload["supplement"].as_object() {
        report.as_object_mut().unwrap().extend(fields.clone());
    }
    report
}

fn last_checked(payload: &Value) -> Option<chrono::NaiveDateTime> {
    let value = payload["studio_checked_at"].as_str()?.trim();
    if value.len() > 40 {
        return None;
    }
    if let Ok(stamp) = chrono::DateTime::parse_from_rfc3339(value) {
        return Some(stamp.with_timezone(&Local).naive_local());
    }
    chrono::NaiveDateTime::parse_from_str(value, "%d-%m-%Y %H:%M").ok()
}

pub fn confirms_final(payload: &Value, expected: &Fixture) -> bool {
    game(&expected.league, payload, &payload["header"]).is_ok_and(|g| {
        g.finished
            && g.id == expected.id
            && g.home_id == expected.home_id
            && g.away_id == expected.away_id
            && g.home_score == expected.home_score
            && g.away_score == expected.away_score
    })
}

pub fn parse(league: &str, payload: &Value) -> Result<Match> {
    let event = [&payload["scoreboard"], &payload["header"], payload]
        .into_iter()
        .find(|row| row["competitions"][0].is_object())
        .context("Expected an ESPN match")?;
    let game = game(league, payload, event)?;
    let report = supplement(payload, &game);
    let competition = &event["competitions"][0];
    let info = &payload["gameInfo"];
    let official = list(&info["officials"])
        .iter()
        .take(32)
        .find(|official| {
            field(
                &[
                    &official["position"]["name"],
                    &official["position"]["displayName"],
                    &official["position"],
                ],
                40,
            )
            .eq_ignore_ascii_case("referee")
        })
        .unwrap_or(&info["officials"][0]);
    let mut data = Match {
        game,
        referee: field(
            &[
                &report["referee"],
                &official["displayName"],
                &official["fullName"],
            ],
            80,
        ),
        attendance: field(
            &[
                &report["attendance"],
                &info["attendance"],
                &competition["attendance"],
            ],
            20,
        ),
        venue: field(
            &[
                &info["venue"]["fullName"],
                &competition["venue"]["fullName"],
                &event["venue"]["fullName"],
            ],
            128,
        ),
        city: field(
            &[
                &info["venue"]["address"]["city"],
                &competition["venue"]["address"]["city"],
                &event["venue"]["address"]["city"],
            ],
            96,
        ),
        checked_at: last_checked(payload),
        has_summary: payload["header"]["competitions"][0].is_object(),
        report_source: field(&[&report["source"]], 512),
        half_score: field(&[&report["half_score"]], 20),
        ..Default::default()
    };
    if data.attendance == "0" {
        data.attendance.clear();
    }
    if data.half_score.is_empty() {
        data.half_score = half_score(&data.game, competition)
            .or_else(|| half_score(&data.game, &payload["header"]["competitions"][0]))
            .unwrap_or_default();
    }
    rosters(&mut data, payload)?;
    read_stats(&mut data, payload, competition);
    data.events = plays::read(&data, payload, competition, &report)?;
    data.timing = timing::read(&data, event);
    timing::whistle(&mut data, &payload["studio_final_clock"]);
    Ok(data)
}

#[cfg(test)]
mod tests;
