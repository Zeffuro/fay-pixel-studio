use super::{Event, Match, Play, Value, text};

pub(super) fn normalize(code: String, detail: &str) -> String {
    if !code.is_empty() {
        return code;
    }
    match detail {
        t if t.starts_with("first half begins") => "kickoff".to_owned(),
        t if t.starts_with("first half ends") => "halftime".to_owned(),
        t if t.starts_with("second half begins") => "start-2nd-half".to_owned(),
        t if t.starts_with("second half ends") => "end-regular-time".to_owned(),
        t if t.starts_with("delay in match") => "start-delay".to_owned(),
        t if t.starts_with("delay over") => "end-delay".to_owned(),
        _ => code,
    }
}

pub(super) fn complete(plays: &mut Vec<Play>, data: &Match, report: &Value) {
    // Both teams can have an empty key event for the same stoppage.
    let delay = |p: &Play| (p.time, p.event.code == "start-delay");
    let is_delay = |p: &Play| matches!(p.event.code.as_str(), "start-delay" | "end-delay");
    let mut delays: std::collections::HashSet<_> = plays
        .iter()
        .filter(|p| is_delay(p) && !p.event.detail.is_empty())
        .map(delay)
        .collect();
    plays.retain(|p| !is_delay(p) || !p.event.detail.is_empty() || delays.insert(delay(p)));
    let last = plays
        .iter()
        .map(|p| p.event.period)
        .max()
        .unwrap_or(2)
        .max(2);
    for play in &mut *plays {
        if play
            .event
            .detail
            .to_ascii_lowercase()
            .starts_with("match ends")
        {
            play.event.period = last;
            play.time = (last, 1000, 0);
        }
    }
    if report.as_object().is_none_or(|fields| fields.is_empty()) || !data.game.finished {
        return;
    }
    let end = text(&report["full_time"]).unwrap_or("");
    for (code, period, clock, label) in [
        ("kickoff", 1, "0'", "Kickoff"),
        ("halftime", 1, "", "Half-time"),
        ("end-regular-time", 2, end, "Full-time"),
    ] {
        if !plays.iter().any(|p| p.event.code == code) {
            plays.push(Play {
                cancelled: false,
                team: None,
                time: (period, if code == "kickoff" { 0 } else { 999 }, 0),
                event: Event {
                    code: code.into(),
                    clock: clock.chars().take(16).collect(),
                    period,
                    label: label.into(),
                    ..Default::default()
                },
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::archive::{Match, plays};
    use serde_json::{Value, json};

    #[test]
    fn commentary_without_play_ids_preserves_periods_and_orders_the_final_whistle_last() {
        let data = json!({
            "commentary": [
                {"sequence": 0, "text": "First Half begins."},
                {
                    "sequence": 1,
                    "text": "First Half ends, Home 1, Away 0.",
                    "time": {"displayValue": "45'+1'"}
                },
                {
                    "sequence": 2,
                    "text": "Second Half begins Home 1, Away 0.",
                    "time": {"displayValue": "45'"}
                },
                {
                    "sequence": 3,
                    "text": "Second Half ends, Home 2, Away 0.",
                    "time": {"displayValue": "90'+7'"}
                },
                {
                    "sequence": 4,
                    "text": "Match ends, Home 2, Away 0.",
                    "time": {"displayValue": ""}
                }
            ]
        });
        let events = plays::read(&Match::default(), &data, &Value::Null, &Value::Null).unwrap();
        assert_eq!(
            events
                .iter()
                .map(|e| (e.period, e.code.as_str()))
                .collect::<Vec<_>>(),
            [
                (1, "kickoff"),
                (1, "halftime"),
                (2, "start-2nd-half"),
                (2, "end-regular-time"),
                (2, "")
            ]
        );
        assert_eq!(events.last().unwrap().id, "seq:4");
    }
}
