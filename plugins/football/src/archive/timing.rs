use super::{Event, Match, plays, text};
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeriodTiming {
    pub end_clock: String,
    pub announced_minutes: Option<u8>,
}

impl Match {
    pub fn reported_periods(&self) -> impl Iterator<Item = (u8, &PeriodTiming)> {
        self.timing
            .iter()
            .enumerate()
            .filter_map(|(index, timing)| {
                (!timing.end_clock.is_empty() || timing.announced_minutes.is_some())
                    .then_some((index as u8 + 1, timing))
            })
    }
}

impl Event {
    pub fn announced_minutes(&self) -> Option<u8> {
        if !self.detail.bytes().any(|b| b.is_ascii_digit()) {
            return None;
        }
        announcement(&self.detail.to_ascii_lowercase())
    }
}

pub(super) fn announcement(detail: &str) -> Option<u8> {
    let word = |ch: char| ch.is_alphanumeric() || ch == '_';
    detail.match_indices("minute").find_map(|(i, _)| {
        let (before, phrase) = detail.split_at(i);
        let suffix = phrase
            .strip_prefix("minutes")
            .or_else(|| phrase.strip_prefix("minute"))?;
        let after = suffix
            .strip_prefix(" of added time")
            .or_else(|| suffix.strip_prefix(" of stoppage time"))?;
        if after.starts_with(word) || !before.ends_with(char::is_whitespace) {
            return None;
        }
        let prefix = before.trim_end();
        let start = prefix.trim_end_matches(|c: char| c.is_ascii_digit());
        let number = &prefix[start.len()..];
        if start.ends_with(word) || number.len() > 2 {
            return None;
        }
        number.parse().ok()
    })
}

fn final_clock(data: &Match, event: &Value) -> Option<(usize, String)> {
    if !data.game.finished {
        return None;
    }
    let status = if event["status"]["type"].is_object() {
        &event["status"]
    } else {
        &event["competitions"][0]["status"]
    };
    let raw = text(&status["displayClock"])?;
    if raw.len() > 16 {
        return None;
    }
    let (clock, minute, _) = plays::clock(raw);
    if minute == 0 {
        return None;
    }
    let period = match status["period"].as_u64().unwrap_or_default() {
        0 if minute <= 90 && data.events.iter().all(|e| e.period <= 2) => 2,
        n @ (2 | 4) => n,
        _ => return None,
    };
    Some((period as usize - 1, clock))
}

fn identity(game: &crate::live::Fixture) -> Value {
    serde_json::json!([
        game.id,
        game.home_id,
        game.away_id,
        game.home_score,
        game.away_score
    ])
}

pub fn record_final_clock(payload: &mut Value, game: &crate::live::Fixture) {
    if game.finished
        && let Some(time) = game.whistle_time()
        && payload.is_object()
    {
        payload["studio_final_clock"] = serde_json::json!({
            "fixture": identity(game), "period": time.period, "clock": time.clock,
        });
    }
}

pub(super) fn whistle(data: &mut Match, recorded: &Value) {
    let game = &mut data.game;
    let index = match (game.clock.as_str(), game.period) {
        ("HT", 1 | 3) | ("FT", 2 | 4) => game.period - 1,
        ("HT", 0) => 0,
        ("FT", 0) if data.events.iter().all(|e| e.period <= 2) => 1,
        _ => {
            game.whistle = None;
            return;
        }
    };
    let end = &mut data.timing[usize::from(index)].end_clock;
    if let Some(time) = crate::live::Whistle::read(&game.clock, game.period, end) {
        game.whistle = Some(time);
    } else if game.finished
        && game.whistle_time().is_none()
        && recorded["period"].as_u64() == Some(u64::from(index + 1))
        && recorded["fixture"] == identity(game)
        && let Some(clock) = recorded["clock"].as_str().filter(|s| s.len() <= 16)
        && let Some(time) = crate::live::Whistle::read(&game.clock, index + 1, clock)
    {
        end.clone_from(&time.clock);
        game.whistle = Some(time);
    }
}

pub(super) fn read(data: &Match, event: &Value) -> [PeriodTiming; 4] {
    let mut timing = <[PeriodTiming; 4]>::default();
    if let Some((index, clock)) = final_clock(data, event) {
        timing[index].end_clock = clock;
    }
    for play in &data.events {
        if matches!(play.period, 1..=4)
            && let Some(n) = play.announced_minutes()
        {
            timing[play.period as usize - 1].announced_minutes = Some(n);
        }
        if play.clock.is_empty() || play.period == 5 {
            continue;
        }
        let detail = play.detail.to_ascii_lowercase();
        let end = if detail.starts_with("first half ends") {
            1
        } else if detail.starts_with("second half ends") {
            2
        } else if detail.contains("extra time ends") {
            match play.period {
                3 | 4 => play.period,
                _ if detail.starts_with("first") => 3,
                _ => 4,
            }
        } else {
            let period = match play.code.as_str() {
                "halftime" if play.period == 3 => 3,
                "halftime" => 1,
                "end-regular-time" => 2,
                _ if detail.starts_with("match ends") && matches!(play.period, 0 | 2 | 4) => {
                    play.period.max(2)
                }
                _ => continue,
            };
            if !timing[period as usize - 1].end_clock.is_empty() {
                continue;
            }
            period
        };
        let (clock, minute, _) = plays::clock(&play.clock);
        if minute > 0 {
            timing[end as usize - 1].end_clock = clock;
        }
    }
    timing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::parse;
    use serde_json::json;

    fn sample(period: u8, clock: &str) -> Value {
        json!({"scoreboard": {
            "id": "123", "date": "2026-12-16T17:45Z",
            "status": {"period": period, "displayClock": clock,
                "type": {"name": "STATUS_FULL_TIME", "state": "post", "completed": true}},
            "competitions": [{"competitors": [
                {"homeAway": "away", "team": {"id": 20, "displayName": "Away"}, "score": 0},
                {"homeAway": "home", "team": {"id": 10, "displayName": "Home"}, "score": 1}
            ]}]
        }})
    }

    #[test]
    fn extracts_only_bounded_minute_announcements() {
        for (detail, minutes) in [
            (
                "Fourth official has announced 0 minutes of added time.",
                Some(0),
            ),
            ("1 MINUTE of STOPPAGE TIME", Some(1)),
            ("Now (12  minutes of added time).", Some(12)),
            ("100 minutes of added time", None),
            ("a4 minutes of added time", None),
            ("4 minutes of added timeout", None),
            ("3 minutes played in stoppage time", None),
            ("Clock is in added time", None),
        ] {
            let event = Event {
                detail: detail.into(),
                clock: "90+3'".into(),
                ..Default::default()
            };
            assert_eq!(event.announced_minutes(), minutes, "{detail}");
        }
    }

    #[test]
    fn official_announcements_are_independent_of_the_end_whistle_and_final_scoreboard() {
        let mut payload = sample(2, "90'+3'");
        payload["commentary"] = json!([
            {
                "time": {"displayValue": "45'"},
                "text": "Fourth official has announced 0 minutes of added time."
            },
            {"time": {"displayValue": "45'+1'"}, "text": "First Half ends, Home 0, Away 0."},
            {
                "time": {"displayValue": "90'+1'"},
                "text": "Fourth official has announced 3 minutes of added time."
            },
            {"time": {"displayValue": "90'+4'"}, "text": "Second Half ends, Home 1, Away 0."},
            {"time": {"displayValue": "90'+5'"}, "text": "Match ends, Home 1, Away 0."}
        ]);
        let m = parse("", &payload).unwrap();
        assert_eq!(m.game.clock, "FT");
        assert_eq!(m.game.whistle_time().unwrap().clock, "90+4'");
        assert_eq!(m.reported_periods().count(), 2);
        assert_eq!(m.timing[0].end_clock, "45+1'");
        assert_eq!(m.timing[0].announced_minutes, Some(0));
        assert_eq!(m.timing[1].end_clock, "90+4'");
        assert_eq!(m.timing[1].announced_minutes, Some(3));
    }

    #[test]
    fn extra_halves_are_distinct_and_shootouts_are_excluded() {
        let mut payload = sample(5, "120'");
        payload["keyEvents"] = json!([
            {"period": {"number": 3}, "text": "1 minute of stoppage time."},
            {"clock": {"displayValue": "105+2'"}, "text": "First Half Extra Time ends."},
            {"clock": {"displayValue": "120'"}, "text": "2 minutes of added time."},
            {"clock": {"displayValue": "120+3'"}, "text": "Second Half Extra Time ends."},
            {"period": {"number": 5}, "text": "Match ends.", "clock": {"displayValue": "120'"}}
        ]);
        let m = parse("", &payload).unwrap();
        assert!(m.game.whistle_time().is_none());
        assert_eq!(
            m.reported_periods().map(|(p, _)| p).collect::<Vec<_>>(),
            [3, 4]
        );
        assert_eq!(m.timing[2].end_clock, "105+2'");
        assert_eq!(m.timing[2].announced_minutes, Some(1));
        assert_eq!(m.timing[3].end_clock, "120+3'");
        assert_eq!(m.timing[3].announced_minutes, Some(2));
    }

    #[test]
    fn uses_valid_final_clocks_and_supplements_but_never_turns_a_live_clock_into_a_whistle() {
        for (period, clock) in [(0, "90'+3'"), (2, "90+3'"), (4, "120'+3'")] {
            let m = parse("", &sample(period, clock)).unwrap();
            let (n, timing) = m.reported_periods().next().unwrap();
            assert_eq!(n, period.max(2));
            assert_eq!(timing.end_clock, if n == 4 { "120+3'" } else { "90+3'" });
            assert_eq!(timing.announced_minutes, None);
        }
        for (period, clock) in [(2, "FT"), (2, "0:00"), (5, "120'"), (0, "120'")] {
            assert_eq!(
                parse("", &sample(period, clock))
                    .unwrap()
                    .reported_periods()
                    .count(),
                0
            );
        }
        let mut payload = sample(2, "FT");
        payload["supplement"] = json!({"full_time": "90'"});
        let supplemented = parse("", &payload).unwrap();
        assert_eq!(supplemented.timing[1].end_clock, "90'");
        assert_eq!(supplemented.game.whistle_time().unwrap().clock, "90'");
        payload["scoreboard"]["status"] = json!({
            "period": 2,
            "displayClock": "90+2'",
            "type": {"name": "STATUS_IN_PROGRESS", "state": "in"}
        });
        payload["commentary"] = json!([
            {"text": "4 minutes of added time."},
            {"time": {"displayValue": "90'"}, "text": "3 minutes of added time."},
            {"time": {"displayValue": "90+2'"}, "text": "Corner, Home."}
        ]);
        let m = parse("", &payload).unwrap();
        assert_eq!(m.reported_periods().count(), 1);
        assert_eq!(m.timing[1].announced_minutes, Some(3));
        assert!(m.timing[1].end_clock.is_empty());
    }
}
