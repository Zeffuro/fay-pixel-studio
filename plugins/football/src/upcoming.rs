use crate::live::{self, Fixture};
use anyhow::{Context, Result, ensure};
use chrono::{Local, Utc};
use serde_json::Value;

pub fn next(team: &str) -> Result<Option<Fixture>> {
    ensure!(
        (1..=20).contains(&team.len()) && team.bytes().all(|b| b.is_ascii_digit()),
        "Invalid team ID"
    );
    let data = live::request("all", &format!("teams/{team}/schedule?fixture=true"))?;
    read(&data, team, Utc::now().timestamp())
}

fn read(data: &Value, team: &str, now: i64) -> Result<Option<Fixture>> {
    let events = data["events"].as_array().context("Missing team schedule")?;
    Ok(events
        .iter()
        .filter_map(|row| {
            let start = live::kickoff(&row["date"])?;
            if start.timestamp() <= now {
                return None;
            }
            let local = start.with_timezone(&Local);
            let mut game = live::fixture(row, local.format("%H:%M").to_string())?;
            if (game.home_id != team && game.away_id != team)
                || game.status != "STATUS_SCHEDULED"
                || game.live
                || game.finished
            {
                return None;
            }
            let league = row["league"]["slug"].as_str().unwrap_or_default();
            game.league = live::LEAGUES
                .iter()
                .find(|(code, _)| *code == league)
                .map_or("all", |p| p.0)
                .into();
            game.kickoff_unix = start.timestamp();
            Some(game)
        })
        .min_by_key(|game| game.kickoff_unix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn upcoming_filters_other_clubs_postponements_and_old_dates() {
        let row = |date: &str, status: &str, team: &str| {
            json!({"id": "123", "date": date, "league": {"slug": "ned.1"},
            "competitions": [{"status": {"type": {"name": status, "state": "pre"}}, "competitors": [
                {"homeAway": "home", "team": {"id": team, "shortDisplayName": "FEY"}},
                {"homeAway": "away", "team": {"id": "152", "shortDisplayName": "TWE"}}]}]})
        };
        let data = json!({"events": [
            row("2026-12-10T13:30Z", "STATUS_SCHEDULED", "142"),
            row("2026-12-19T13:30Z", "STATUS_POSTPONED", "142"),
            row("2026-12-19T12:30Z", "STATUS_SCHEDULED", "1"),
            row("2027-01-03T13:30Z", "STATUS_SCHEDULED", "142"),
            row("2026-12-20T13:30Z", "STATUS_SCHEDULED", "142")
        ]});
        let t = |date| live::kickoff(&json!(date)).unwrap().timestamp();
        let game = read(&data, "142", t("2026-12-18T00:00Z")).unwrap().unwrap();
        assert_eq!(game.kickoff_unix, t("2026-12-20T13:30Z"));
        assert_eq!(game.league, "ned.1");
        assert!(read(&data, "21", 0).unwrap().is_none());
        assert!(next("../").is_err());
    }
}
