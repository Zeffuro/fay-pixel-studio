use super::{Fixture, id, text};
use anyhow::{Result, ensure};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lineup {
    pub formation: String,
    pub starters: Vec<Starter>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Starter {
    pub id: String,
    pub name: String,
    pub number: String,
}

pub fn lineups(game: &Fixture) -> Result<[Lineup; 2]> {
    let data = crate::archive::fetch(&game.league, &game.id)?;
    parse(&data, game)
}

fn formation(value: &Value) -> Option<String> {
    let value = text(value)?;
    if value.len() > 15 {
        return None;
    }
    let lines: Vec<_> = value.split('-').map(str::trim).collect();
    (lines.len() >= 2
        && lines
            .iter()
            .all(|part| matches!(part.as_bytes(), [b'1'..=b'9']))
        && lines.iter().map(|s| s.as_bytes()[0] - b'0').sum::<u8>() == 10)
        .then(|| lines.join("-"))
}

fn jersey(value: &Value) -> Option<String> {
    id(value).filter(|number| number.len() <= 3)
}

pub(super) fn parse(data: &Value, game: &Fixture) -> Result<[Lineup; 2]> {
    ensure!(
        id(&data["header"]["id"]).as_ref() == Some(&game.id),
        "Unexpected match"
    );
    ensure!(game.home_id != game.away_id, "Invalid match teams");
    let teams = [&game.home_id, &game.away_id];
    let mut result = [Lineup::default(), Lineup::default()];
    let mut seen = HashSet::new();
    for team in data["rosters"].as_array().into_iter().flatten() {
        let Some(team_id) = id(&team["team"]["id"]) else {
            continue;
        };
        let Some(index) = teams.iter().position(|&s| *s == team_id) else {
            continue;
        };
        let side = &mut result[index];
        if let Some(shape) = formation(&team["formation"]) {
            side.formation = shape;
        }
        for row in team["roster"].as_array().into_iter().flatten() {
            if side.starters.len() == 11 {
                break;
            }
            if row["starter"] != true {
                continue;
            }
            let player = &row["athlete"];
            let Some(player_id) = id(&player["id"]) else {
                continue;
            };
            let Some(name) = text(&player["displayName"]).or_else(|| text(&player["fullName"]))
            else {
                continue;
            };
            if !seen.insert(player_id.clone()) {
                continue;
            }
            let number = jersey(&row["jersey"])
                .or_else(|| jersey(&player["jersey"]))
                .unwrap_or_default();
            let name = name
                .chars()
                .take(80)
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            side.starters.push(Starter {
                id: player_id,
                name,
                number,
            });
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn game() -> Fixture {
        Fixture {
            id: "705449".into(),
            league: "ned.1".into(),
            home_id: "140".into(),
            away_id: "142".into(),
            ..Default::default()
        }
    }

    #[test]
    fn lineups_match_team_ids_and_keep_only_named_starters_with_their_numbers() {
        let data = json!({
            "header": {"id": 705449},
            "rosters": [
                {
                    "team": {"id": "142"},
                    "formation": "4-2-3-1",
                    "roster": [
                        {
                            "starter": true,
                            "jersey": "07",
                            "athlete": {"id": 1, "displayName": "A. Bos", "jersey": "22"}
                        },
                        {"starter": false, "athlete": {"id": 2, "displayName": "Reserve"}},
                        {"starter": true, "athlete": {"id": "1", "displayName": "Duplicate"}},
                        {
                            "starter": true,
                            "athlete": {"id": 3, "fullName": "J. van Dam", "jersey": 10}
                        },
                        {"starter": "false", "athlete": {"id": 4, "displayName": "Unknown"}},
                        {"starter": true, "athlete": {"id": 5}},
                        {"starter": true, "athlete": {"id": 6, "displayName": "Pérez"}}
                    ]
                },
                {"team": {"id": 99}, "formation": "3-5-2"},
                {"team": {"id": 140}, "formation": "4-3-3"}
            ]
        });
        let [home, away] = parse(&data, &game()).unwrap();
        assert_eq!(home.formation, "4-3-3");
        assert!(home.starters.is_empty());
        assert_eq!(away.formation, "4-2-3-1");
        assert_eq!(
            away.starters,
            [
                Starter {
                    id: "1".into(),
                    name: "A. Bos".into(),
                    number: "07".into()
                },
                Starter {
                    id: "3".into(),
                    name: "J. van Dam".into(),
                    number: "10".into()
                },
                Starter {
                    id: "6".into(),
                    name: "Pérez".into(),
                    number: String::new()
                },
            ]
        );
    }

    #[test]
    fn lineups_reject_other_matches_and_never_fill_missing_data() {
        let mut game = game();
        assert!(parse(&json!({"header": {"id": "1"}}), &game).is_err());
        let empty = json!({
            "header": {"id": "705449"},
            "rosters": [{"team": {"id": 140}, "formation": "4-3-2"}]
        });
        assert_eq!(
            parse(&empty, &game).unwrap(),
            [Lineup::default(), Lineup::default()]
        );
        for bad in ["", "1&event=2", "+2"] {
            game.id = bad.into();
            assert!(lineups(&game).is_err());
        }
    }
}
