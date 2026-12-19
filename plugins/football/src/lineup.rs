use crate::live::{Fixture, Lineup};
use anyhow::{Result, ensure};
use pixel_core::{Layer, Scene, Source, validate_size};
use serde_json::{Value, json};

pub const ID: &str = "football.lineup";
const CARD_MS: u64 = 2200;
const FORMATION_MS: u64 = 3000;

pub fn clips(
    game: &Fixture,
    sides: &[Lineup; 2],
    players: bool,
    side: Option<usize>,
) -> Vec<(Scene, u64)> {
    let mut clips = Vec::new();
    for (index, lineup) in sides.iter().enumerate() {
        if side.is_some_and(|s| s != index) || (players && lineup.starters.is_empty()) {
            continue;
        }
        let team = [&game.home, &game.away][index];
        let club = [&game.home_id, &game.away_id][index];
        let mut settings = json!({"team": team, "away": index == 1, "club_id": club});
        let scene = |name, settings| Scene {
            name,
            layers: vec![Layer::new(ID, settings)],
        };
        if !lineup.formation.is_empty() {
            settings["formation"] = json!(lineup.formation);
            clips.push((
                scene(format!("{team} {}", lineup.formation), settings.clone()),
                FORMATION_MS,
            ));
        }
        if players {
            // Four cards per clip leave room for both formations and all 22 starters in one batch.
            for group in lineup.starters[..lineup.starters.len().min(11)].chunks(4) {
                let cards: Vec<_> = group
                    .iter()
                    .map(|p| json!({"name": p.name, "number": p.number, "player_id": p.id}))
                    .collect();
                settings["cards"] = cards.into();
                let label = group
                    .iter()
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                clips.push((
                    scene(format!("{team}  {label}"), settings.clone()),
                    CARD_MS * group.len() as u64,
                ));
            }
        }
    }
    clips
}

pub(super) fn prepare(settings: &Value, size: (u32, u32)) -> Result<Box<dyn Source>> {
    validate_size(size)?;
    let team = settings["team"].as_str().unwrap_or_default();
    ensure!(!team.is_empty() && team.len() <= 40, "Invalid team");
    let mut group = settings.clone();
    if let Some(players) = group.get_mut("cards").and_then(Value::as_array_mut) {
        ensure!((1..=4).contains(&players.len()), "Invalid player group");
        for player in &mut *players {
            let name = player["name"].as_str().unwrap_or_default();
            let number = player["number"].as_str().unwrap_or_default();
            ensure!(
                !name.trim().is_empty() && name.chars().take(81).count() <= 80 && number.len() <= 3,
                "Invalid player"
            );
            player["role"] = if number.is_empty() && player["player_id"].is_null() {
                "info"
            } else {
                "player"
            }
            .into();
            player["label"] = team.into();
        }
        let card_ms = settings["card_ms"]
            .as_u64()
            .unwrap_or(CARD_MS)
            .clamp(750, 30_000);
        group["duration_ms"] = (card_ms * players.len() as u64).into();
        if settings["name_style"].is_null() {
            group["name_style"] = "full".into();
        }
    } else {
        let formation = settings["formation"].as_str().unwrap_or_default();
        ensure!(
            !formation.is_empty() && formation.len() <= 15,
            "Invalid formation"
        );
        group["cards"] = json!([{"role": "info", "label": team, "name": formation}]);
        group["duration_ms"] = FORMATION_MS.into();
    }
    crate::cards::prepare(&group, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lineup_cards_keep_the_number_fixed_while_the_name_scrolls_and_change_on_cue() {
        let settings = json!({"team": "FEY", "cards": [
            {"number": "19", "name": "Sebastiaan van der Meer"},
            {"number": "8", "name": "Bakker"}
        ]});
        for (w, h) in [(64, 16), (32, 32)] {
            let source = prepare(&settings, (w, h)).unwrap();
            let paint = |ms| {
                let mut pixels = vec![[0; 4]; (w * h) as usize];
                source.paint(ms, &mut pixels);
                pixels
            };
            let first = paint(0);
            let end = paint(CARD_MS - 1);
            let next = paint(CARD_MS);
            let split = (w * (h * 7 / 16)) as usize;
            assert_eq!(first[..split], end[..split]);
            assert_ne!(first[split..], end[split..]);
            assert!(first[..split].contains(&[255, 230, 101, 255]));
            assert_ne!(end[..split], next[..split]);
            assert_eq!(paint(2 * CARD_MS - 1), paint(u64::MAX));
        }
    }
}
