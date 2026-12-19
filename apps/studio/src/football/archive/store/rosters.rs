use super::{Fixture, Value, archive, merge};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
struct Team {
    entry: Value,
    players: Vec<(String, Value)>,
}

fn text(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.trim().is_empty())
}

fn teams(data: &mut Value, game: &Fixture) -> [Team; 2] {
    let mut result = [Team::default(), Team::default()];
    let mut seen = HashSet::new();
    let Value::Array(entries) = data["rosters"].take() else {
        return result;
    };
    for mut entry in entries {
        let Some(away) = archive::side(game, &entry["team"]) else {
            continue;
        };
        if entry["team"]["id"].is_null() {
            entry["team"]["id"] =
                Value::String(if away { &game.away_id } else { &game.home_id }.clone());
        }
        let team = &mut result[usize::from(away)];
        if let Value::Array(rows) = entry["roster"].take() {
            for row in rows {
                let athlete = &row["athlete"];
                if let Some(id) = archive::player_id(&row)
                    && (text(&athlete["displayName"]) || text(&athlete["fullName"]))
                    && seen.insert(id.clone())
                {
                    team.players.push((id, row));
                }
            }
        }
        if !text(&entry["formation"]) {
            entry["formation"] = Value::Null;
        }
        if team.entry.is_null() {
            team.entry = entry;
        } else {
            merge(&mut team.entry, entry);
        }
    }
    result
}

fn update_player(saved: &mut Value, row: Value, lineup: bool) {
    if lineup && !row["starter"].is_boolean() {
        saved["starter"] = Value::Bool(false);
    }
    // Alternate ESPN fields must take precedence over their saved aliases.
    if text(&row["athlete"]["fullName"]) {
        saved["athlete"]["displayName"] = Value::Null;
    }
    if text(&row["athlete"]["jersey"]) || row["athlete"]["jersey"].is_number() {
        saved["jersey"] = Value::Null;
    }
    if row["statistics"]
        .as_array()
        .is_some_and(|stats| !stats.is_empty())
    {
        saved["stats"] = Value::Null;
    }
    let position = &row["position"];
    if ["displayName", "name", "abbreviation"]
        .iter()
        .any(|key| text(&position[key]))
    {
        saved["position"] = Value::Null;
    }
    merge(saved, row);
}

pub(super) fn refresh_stats(old: &mut Value, saved: &Fixture, new: &mut Value, game: &Fixture) {
    let mut clubs = [None, None];
    for (data, fixture) in [(old, saved), (&mut *new, game)] {
        let Some(boxscore) = data["boxscore"].as_object_mut() else {
            continue;
        };
        if let Some(Value::Array(rows)) = boxscore.remove("teams") {
            for row in rows.into_iter().take(2) {
                if let Some(away) = archive::side(fixture, &row["team"])
                    && archive::has_stats(&row)
                {
                    clubs[usize::from(away)] = Some(row);
                }
            }
        }
    }
    if clubs.iter().any(Option::is_some) {
        if !new["boxscore"].is_object() {
            new["boxscore"] = serde_json::json!({});
        }
        new["boxscore"]["teams"] = Value::Array(clubs.into_iter().flatten().collect());
    }
}

pub(super) fn refresh(old: &mut Value, saved: &Fixture, new: &mut Value, game: &Fixture) {
    if new["rosters"].as_array().is_none_or(Vec::is_empty) {
        if !new["rosters"].is_null() {
            new["rosters"] = Value::Null;
        }
        if !old["rosters"].is_array()
            || (saved.home_name == game.home_name && saved.away_name == game.away_name)
        {
            return;
        }
    }
    let incoming = teams(new, game);
    let updated: HashSet<_> = incoming
        .iter()
        .flat_map(|t| t.players.iter().map(|(id, _)| id.clone()))
        .collect();
    let mut result = Vec::new();
    for (mut previous, next) in teams(old, saved).into_iter().zip(incoming) {
        if previous.entry.is_null() && next.entry.is_null() {
            continue;
        }
        if previous.entry.is_null() {
            previous.entry = next.entry;
        } else {
            merge(&mut previous.entry, next.entry);
        }
        let players = if next.players.is_empty() {
            previous
                .players
                .into_iter()
                .filter(|(id, _)| !updated.contains(id))
                .map(|(_, p)| p)
                .collect()
        } else {
            let mut by_id: HashMap<_, _> = previous.players.into_iter().collect();
            let lineup = next.players.iter().any(|(_, row)| row["starter"] == true);
            next.players
                .into_iter()
                .map(|(id, row)| {
                    if let Some(mut player) = by_id.remove(&id) {
                        update_player(&mut player, row, lineup);
                        player
                    } else {
                        row
                    }
                })
                .collect()
        };
        previous.entry["roster"] = Value::Array(players);
        result.push(previous.entry);
    }
    old["rosters"] = Value::Array(result);
}
