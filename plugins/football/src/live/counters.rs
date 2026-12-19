use super::{Fixture, category, id, text};
use crate::archive::{Event, Kind};
use serde_json::Value;

const STATS: [(&str, &str, Kind, &str); 4] = [
    ("wonCorners", "corner-awarded", Kind::Other, "Corner"),
    ("redCards", "red-card", Kind::Red, "Red card"),
    ("yellowCards", "yellow-card", Kind::Yellow, "Yellow card"),
    ("penaltyKickShots", "penalty", Kind::Other, "Penalty"),
];

#[derive(Clone, Debug, Default)]
pub struct Counters {
    pub totals: [[Option<u16>; 4]; 2],
    pub commentary: bool,
    pub period: u8,
}

impl Counters {
    pub(super) fn read(game: &Fixture, data: &Value) -> Self {
        let period = super::period(&data["header"]["competitions"][0]["status"]);
        let mut counters = Self {
            commentary: data["commentary"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty()),
            period,
            ..Default::default()
        };
        for team in data["boxscore"]["teams"]
            .as_array()
            .into_iter()
            .flatten()
            .take(2)
        {
            let team_id = id(&team["team"]["id"]);
            let Some(side) = [&game.home_id, &game.away_id]
                .iter()
                .position(|&id| Some(id) == team_id.as_ref())
            else {
                continue;
            };
            for stat in team["statistics"]
                .as_array()
                .into_iter()
                .flatten()
                .take(128)
            {
                let Some(i) = STATS
                    .iter()
                    .position(|&(name, ..)| text(&stat["name"]) == Some(name))
                else {
                    continue;
                };
                counters.totals[side][i] = id(&stat["displayValue"])
                    .or_else(|| id(&stat["value"]))
                    .and_then(|n| n.parse().ok());
            }
        }
        counters
    }

    pub(super) fn fallback(&mut self, next: &Self, game: &Fixture, plays: &[Event]) -> Vec<Event> {
        let mut result = Vec::new();
        let period = if game.period > 0 {
            game.period
        } else {
            next.period
        };
        if game.live && game.clock != "HT" && period > 0 {
            let mut phase = |code: &str, label: &str| {
                result.push(Event {
                    code: code.into(),
                    label: label.into(),
                    clock: game.clock.clone(),
                    period,
                    ..Default::default()
                })
            };
            if game.clock.contains('+') && period < 5 {
                phase("added-time", "Added time");
            }
            if period == 5 {
                phase("start-shootout", "Shootout");
            } else if period > 2 {
                phase("start-extra", "Extra time");
            }
        }
        for (side, totals) in next.totals.iter().enumerate() {
            for (i, &count) in totals.iter().enumerate() {
                let Some(count) = count else { continue };
                let previous = self.totals[side][i].get_or_insert(count);
                if count <= *previous {
                    continue;
                }
                *previous = count;
                if next.commentary {
                    continue;
                }
                let (name, code, kind, label) = STATS[i];
                let event = Event {
                    id: format!("stat-{side}-{name}-{count}"),
                    label: label.into(),
                    clock: game.clock.clone(),
                    period,
                    kind,
                    code: code.into(),
                    away: side == 1,
                    ..Default::default()
                };
                let detailed = plays.iter().any(|e| {
                    category(e) == category(&event)
                        || (code == "penalty" && matches!(e.kind, Kind::Miss | Kind::Penalty))
                });
                if !detailed {
                    result.push(event);
                }
            }
        }
        result
    }
}
