use std::{collections::HashSet, sync::LazyLock};

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::Value;

mod lineup;
mod range;
mod whistle;
pub use lineup::{Lineup, Starter, lineups};
pub use range::scoreboards;
pub use whistle::Whistle;
mod details;
pub(crate) use details::snapshot;
pub use details::{DetailTracker, Notice, Summary, summary};
mod category;
pub use category::category;
mod counters;
pub use counters::Counters;

const ESPN: &str = "https://site.api.espn.com/apis/site/v2/sports/soccer";
const DATE: &str = "%Y%m%d";
const MAX_RESPONSE: u64 = 8 * 1024 * 1024;
pub const LEAGUES: &[(&str, &str)] = &[
    ("ned.1", "Eredivisie"),
    ("ned.cup", "KNVB Beker"),
    ("uefa.champions", "Champions League"),
    ("uefa.europa", "Europa League"),
    ("uefa.europa.conf", "Conference League"),
    ("ned.2", "Eerste Divisie"),
    ("eng.1", "Premier League"),
    ("esp.1", "LaLiga"),
    ("ger.1", "Bundesliga"),
    ("ita.1", "Serie A"),
    ("fra.1", "Ligue 1"),
    ("bel.1", "Belgian Pro League"),
    ("por.1", "Primeira Liga"),
    ("eng.2", "English League Championship"),
    ("fra.w.1", "French Première Ligue"),
    ("fra.coupe_de_france", "Coupe de France"),
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Club {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Fixture {
    pub id: String,
    pub league: String,
    pub home_id: String,
    pub away_id: String,
    pub home: String,
    pub away: String,
    pub home_name: String,
    pub away_name: String,
    pub home_score: u8,
    pub away_score: u8,
    pub kickoff: String,
    pub kickoff_unix: i64,
    pub clock: String,
    pub whistle: Option<Whistle>,
    pub period: u8,
    pub status: String,
    pub live: bool,
    pub finished: bool,
}

static CLIENT: LazyLock<pixel_http::Agent> =
    LazyLock::new(|| pixel_http::https(3, 8, pixel_http::Status::RejectErrors));

pub(crate) fn request(league: &str, path: &str) -> Result<Value> {
    ensure!(
        league == "all" || LEAGUES.iter().any(|&(code, _)| code == league),
        "Unknown competition"
    );
    let mut response = CLIENT.get(format!("{ESPN}/{league}/{path}")).call()?;
    ensure!(
        response.status().is_success(),
        "ESPN returned {}",
        response.status()
    );
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE)
        .read_to_vec()?;
    serde_json::from_slice(&bytes).context("Invalid ESPN response")
}

pub fn today() -> String {
    Local::now().format(DATE).to_string()
}

pub fn clubs(league: &str) -> Result<Vec<Club>> {
    read_clubs(&request(league, "teams?limit=200")?)
}

pub fn fixtures(league: &str, date: &str) -> Result<Vec<Fixture>> {
    ensure!(
        date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()),
        "Expected YYYYMMDD"
    );
    let day = NaiveDate::parse_from_str(date, DATE)?;
    ensure!(
        ("00010102"..="99991230").contains(&date),
        "Date out of range"
    );
    let mut events = Vec::new();
    for query in range::days(day, &Local)? {
        let mut data = request(
            league,
            &format!("scoreboard?dates={}&limit=200", query.format(DATE)),
        )?;
        let rows = data
            .get_mut("events")
            .and_then(Value::as_array_mut)
            .context("Missing ESPN fixtures")?;
        events.append(rows);
    }
    let mut fixtures = read_fixtures(&events, day..=day, &Local)?;
    for game in &mut fixtures {
        game.league = league.into();
    }
    Ok(fixtures)
}

fn scoreboard_days(day: NaiveDate, local_offset: i32) -> Result<[NaiveDate; 2]> {
    // ESPN uses US Eastern dates and its soccer endpoint rejects date ranges.
    let neighbor = if local_offset <= -5 * 3600 {
        day.succ_opt()
    } else {
        day.pred_opt()
    };
    Ok([day, neighbor.context("Date out of range")?])
}

pub(crate) fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

pub(crate) fn id(value: &Value) -> Option<String> {
    if let Some(number) = value.as_u64() {
        return Some(number.to_string());
    }
    let id = text(value)?;
    (id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit())).then(|| id.to_owned())
}

fn club(team: &Value) -> Option<Club> {
    let name = text(&team["shortDisplayName"]).or_else(|| text(&team["displayName"]))?;
    Some(Club {
        id: id(&team["id"])?,
        name: name.chars().take(80).collect(),
    })
}

fn read_clubs(data: &Value) -> Result<Vec<Club>> {
    let mut clubs = Vec::new();
    let mut seen = HashSet::new();
    for sport in data["sports"].as_array().context("Missing ESPN sports")? {
        for league in sport["leagues"]
            .as_array()
            .context("Missing ESPN leagues")?
        {
            for entry in league["teams"].as_array().context("Missing ESPN teams")? {
                if let Some(club) = club(&entry["team"])
                    && seen.insert(club.id.clone())
                {
                    clubs.push(club);
                }
            }
        }
    }
    ensure!(!clubs.is_empty(), "No ESPN clubs available");
    clubs.sort_by_cached_key(|club| club.name.to_lowercase());
    Ok(clubs)
}

pub(crate) fn kickoff(value: &Value) -> Option<DateTime<Utc>> {
    let date = text(value)?;
    if let Ok(utc) = NaiveDateTime::parse_from_str(date, "%Y-%m-%dT%H:%MZ") {
        return Some(utc.and_utc());
    }
    DateTime::parse_from_rfc3339(date)
        .ok()
        .map(|dt| dt.to_utc())
}

fn read_fixtures(
    events: &[Value],
    days: std::ops::RangeInclusive<NaiveDate>,
    tz: &impl TimeZone,
) -> Result<Vec<Fixture>> {
    Ok(fixture_rows(events, days, tz)?
        .into_iter()
        .map(|(game, _)| game)
        .collect())
}

fn fixture_rows<'a>(
    events: &'a [Value],
    days: std::ops::RangeInclusive<NaiveDate>,
    tz: &impl TimeZone,
) -> Result<Vec<(Fixture, &'a Value)>> {
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    let mut invalid = 0;
    for event in events {
        let Some(start) = kickoff(&event["date"]) else {
            invalid += 1;
            continue;
        };
        let local = start.with_timezone(tz);
        if !days.contains(&local.date_naive()) {
            continue;
        }
        let Some(mut fixture) = fixture(event, local.time().format("%H:%M").to_string()) else {
            invalid += 1;
            continue;
        };
        fixture.kickoff_unix = start.timestamp();
        if seen.insert(fixture.id.clone()) {
            rows.push((fixture, event));
        }
    }
    ensure!(!rows.is_empty() || invalid == 0, "Invalid ESPN fixtures");
    rows.sort_by_key(|row| row.0.kickoff_unix);
    Ok(rows)
}

fn abbreviation(team: &Value, fallback: &str) -> String {
    text(&team["abbreviation"])
        .unwrap_or(fallback)
        .chars()
        .take(3)
        .collect::<String>()
        .to_uppercase()
}

fn score(side: &Value, scheduled: bool) -> Option<u8> {
    let score = &side["score"];
    if scheduled && (score.is_null() || score == "") {
        return Some(0);
    }
    let value = if score.is_object() {
        score
            .get("value")
            .filter(|v| !v.is_null())
            .unwrap_or(&score["displayValue"])
    } else {
        score
    };
    let number = match value.as_f64() {
        Some(n) if n.fract() == 0.0 && (0.0..=99.0).contains(&n) => n as u8,
        _ => text(value)?.parse().ok()?,
    };
    (number <= 99).then_some(number)
}

fn half_time(status: &str) -> bool {
    matches!(status, "STATUS_HALFTIME" | "STATUS_END_OF_PERIOD")
}

fn period(status: &Value) -> u8 {
    id(&status["period"])
        .and_then(|n| n.parse().ok())
        .filter(|n| (1..=5).contains(n))
        .unwrap_or_default()
}

pub(crate) fn fixture(event: &Value, kickoff: String) -> Option<Fixture> {
    let competition = &event["competitions"][0];
    let teams = competition["competitors"].as_array()?;
    let home = teams.iter().find(|side| side["homeAway"] == "home")?;
    let away = teams.iter().find(|side| side["homeAway"] == "away")?;
    let home_club = club(&home["team"])?;
    let away_club = club(&away["team"])?;
    let status = if event["status"]["type"].is_object() {
        &event["status"]
    } else {
        &competition["status"]
    };
    let kind = &status["type"];
    let finished = kind["completed"] == true;
    let name = text(&kind["name"]).or_else(|| match text(&kind["state"])? {
        _ if !kind["name"].is_null() => None,
        "post" if finished => Some("STATUS_FULL_TIME"),
        "in" if !finished => Some("STATUS_IN_PROGRESS"),
        "pre" if !finished => Some("STATUS_SCHEDULED"),
        _ => None,
    })?;
    let live = !finished && (kind["state"] == "in" || half_time(name));
    let scheduled = kind["state"] == "pre";
    let display = text(&status["displayClock"])
        .filter(|s| s.len() <= 16)
        .unwrap_or("");
    let clock = if finished {
        "FT".into()
    } else if half_time(name) {
        "HT".into()
    } else if live {
        crate::archive::clock(display).0
    } else {
        kickoff.clone()
    };
    Some(Fixture {
        id: id(&event["id"])?,
        league: String::new(),
        home_id: home_club.id,
        away_id: away_club.id,
        home: abbreviation(&home["team"], &home_club.name),
        away: abbreviation(&away["team"], &away_club.name),
        home_name: home_club.name,
        away_name: away_club.name,
        home_score: score(home, scheduled)?,
        away_score: score(away, scheduled)?,
        kickoff,
        kickoff_unix: 0,
        whistle: Whistle::read(&clock, period(status), display),
        clock,
        period: period(status),
        status: name.chars().take(64).collect(),
        live,
        finished,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MatchEvent {
    Kickoff,
    Goal { home: bool },
    Detail,
    HalfTime,
    Final,
}

#[derive(Default)]
pub struct Tracker {
    id: Option<String>,
    started: bool,
    half: bool,
    finished: bool,
    score: [u8; 2],
    correction: Option<[u8; 2]>,
}

impl Tracker {
    pub fn confirmed_score(&self) -> [u8; 2] {
        self.score
    }

    pub fn observe(&mut self, fixture: &Fixture) -> Vec<MatchEvent> {
        self.observe_at(fixture, Utc::now().timestamp())
    }

    fn observe_at(&mut self, fixture: &Fixture, now: i64) -> Vec<MatchEvent> {
        let mut events = Vec::new();
        let half = half_time(&fixture.status);
        let score = [fixture.home_score, fixture.away_score];
        if self.id.as_deref() != Some(&fixture.id) {
            *self = Self {
                id: Some(fixture.id.clone()),
                started: fixture.live,
                half,
                finished: fixture.finished,
                score,
                correction: None,
            };
            if fixture.live
                && !fixture.finished
                && !half
                && score == [0, 0]
                && fixture.kickoff_unix > 0
                && (0..=90).contains(&now.saturating_sub(fixture.kickoff_unix))
            {
                events.push(MatchEvent::Kickoff);
            }
            return events;
        }
        if self.finished || !(fixture.live || fixture.finished) {
            return events;
        }
        if !self.started && fixture.live && !half {
            events.push(MatchEvent::Kickoff);
        }
        if self.started || fixture.live {
            self.track_goals(score, fixture.finished, &mut events);
        }
        self.started = true;
        if fixture.finished {
            self.finished = true;
            events.push(MatchEvent::Final);
        } else if half && !self.half {
            self.half = true;
            events.push(MatchEvent::HalfTime);
        }
        events
    }

    fn track_goals(&mut self, score: [u8; 2], finished: bool, events: &mut Vec<MatchEvent>) {
        // A single stale poll must not replay a goal. Two lower readings confirm a correction.
        if !finished
            && (score[0] < self.score[0] || score[1] < self.score[1])
            && self.correction != Some(score)
        {
            self.correction = Some(score);
            return;
        }
        self.correction = None;
        for (index, current) in score.into_iter().enumerate() {
            if current > self.score[index] {
                events.push(MatchEvent::Goal { home: index == 0 });
            }
        }
        self.score = score;
    }
}

#[cfg(test)]
mod tests;
