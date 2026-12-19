use crate::{
    archive::{Event, Kind, Match, Player},
    live::category,
};
use pixel_core::{Layer, Scene};
use serde_json::{Value, json};

pub use crate::graphics::encode;
mod render;
pub use render::prepare;
pub use render::{symbol, ticker_ms, ticker_ms_for_size, ticker_pass_ms};
#[cfg(test)]
mod tests;

pub const ID: &str = "football.card";

pub fn compact_highlight(scene: &mut Scene) {
    if let [layer] = scene.layers.as_mut_slice()
        && layer.kind == ID
        && let Some(cards) = layer.settings["cards"].as_array_mut()
    {
        cards.truncate(1);
        layer.settings["name_style"] = "compact".into();
    }
}

fn scene(m: &Match, away: bool, duration_ms: u64, cards: Vec<Value>, name: String) -> Scene {
    let g = &m.game;
    let (club, team) = if away {
        (&g.away_id, &g.away)
    } else {
        (&g.home_id, &g.home)
    };
    let settings = json!({
        "team": team, "away": away, "club_id": club, "duration_ms": duration_ms, "cards": cards
    });
    Scene {
        name,
        layers: vec![Layer::new(ID, settings)],
    }
}

pub fn player(m: &Match, p: &Player, duration_ms: u64) -> Scene {
    let card = json!({
        "role": "player", "label": p.position, "name": p.name, "player_id": p.id, "number": p.jersey
    });
    scene(
        m,
        p.away,
        duration_ms,
        vec![card],
        format!("#{}  {}", p.jersey, p.name),
    )
}

pub fn info(m: &Match, away: bool, title: &str, body: &str, duration_ms: u64) -> Scene {
    let card = json!({"role": "info", "label": title, "name": body});
    scene(m, away, duration_ms, vec![card], format!("{title}  {body}"))
}

fn participant(player: Option<&Player>, id: &str, name: &str, role: &str, label: &str) -> Value {
    json!({
        "role": role, "label": label,
        "name": player.map_or(name, |p| &p.name),
        "number": player.map_or("", |p| &p.jersey),
        "player_id": player.map_or(id, |p| &p.id),
    })
}

pub fn event(m: &Match, e: &Event, duration_ms: u64) -> Scene {
    let tag = category(e);
    if tag.is_empty() {
        let text = e.detail.to_ascii_lowercase();
        let phase = match e.code.as_str() {
            "kickoff" => Some("KO"),
            "halftime" => Some("HT"),
            "end-regular-time" if m.events.iter().any(|e| e.period > 2) => Some("90'"),
            "end-regular-time" => Some("FT"),
            _ if text.starts_with("match ends") => Some("FT"),
            _ => None,
        };
        if let Some(label) = phase {
            let g = &m.game;
            let body = match label {
                "KO" => format!("{} v {}", g.home, g.away),
                "HT" if !m.half_score.is_empty() => m.half_score.replace('–', "-"),
                "FT" => format!("{}-{}", g.home_score, g.away_score),
                _ if !e.clock.is_empty() => e.clock.clone(),
                _ => format!("{} v {}", g.home, g.away),
            };
            return info(m, false, label, &body, duration_ms);
        }
    }
    if tag == "added_time" {
        let (clock, body) = match e.announced_minutes() {
            Some(n) => (e.clock.as_str(), format!("+{n} min")),
            None if !e.clock.is_empty() => ("", e.clock.clone()),
            None => ("", "Added time".into()),
        };
        let card = json!({
            "role": tag,
            "label": "ADD",
            "clock": clock,
            "name": body,
            "banner": true
        });
        return scene(
            m,
            e.away,
            duration_ms,
            vec![card],
            format!("{clock} ADD  {body}"),
        );
    }
    let goal = e.score.map(|[h, a]| format!("{h}-{a}"));
    let (role, title) = match e.kind {
        Kind::Goal => ("goal", goal.as_deref().unwrap_or("GOAL")),
        Kind::OwnGoal => ("own_goal", "OG"),
        Kind::Penalty => ("penalty", "PEN"),
        Kind::Substitution => ("in", "IN"),
        Kind::Yellow => ("yellow", "YC"),
        Kind::Red => ("red", "RC"),
        Kind::Miss => ("miss", "MISS"),
        Kind::Var => ("var", "VAR"),
        Kind::Other => (tag, e.label.as_str()),
    };
    let [primary, partner] = e
        .participants(&m.players)
        .map(|i| i.map(|index| &m.players[index]));
    let mut first = participant(primary, &e.player_id, &e.player, role, title);
    let sub = e.kind == Kind::Substitution;
    let (other_role, other_title) = if sub {
        ("out", "OUT")
    } else if e.score.is_some() || !e.assist.is_empty() {
        ("assist", "AST")
    } else if tag == "foul" {
        ("fouled", "VS")
    } else {
        (tag, title)
    };
    let other = participant(partner, &e.second_id, e.partner(), other_role, other_title);
    let mut cards = Vec::new();
    if first["name"] != "" || !sub || other["name"] == "" {
        if first["name"] == "" {
            let text = if !e.detail.is_empty() {
                &e.detail
            } else {
                &e.label
            };
            let fallback = if e.away { &m.game.away } else { &m.game.home };
            first["name"] = json!(if text.is_empty() {
                fallback.clone()
            } else {
                text.chars().take(100).collect()
            });
            first["banner"] = true.into();
        }
        cards.push(first);
    }
    if other["name"] != ""
        && !cards.iter().any(|c| {
            if c["player_id"] != "" && other["player_id"] != "" {
                other["player_id"] == c["player_id"]
            } else {
                c["name"] == other["name"]
            }
        })
    {
        cards.push(other);
    }
    if sub {
        cards.reverse();
    }
    for card in &mut cards {
        card["clock"] = json!(e.clock);
    }
    let body = cards
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect::<Vec<_>>()
        .join(" / ");
    let name = format!(
        "{} {}  {body}",
        e.clock,
        if e.label.is_empty() { title } else { &e.label }
    );
    scene(m, e.away, duration_ms, cards, name)
}
