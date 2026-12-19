use super::{Fixture, I18n, Scene, feed};
use pixel_core::Layer;
use pixel_football::{cards, live::Lineup};
use serde_json::json;

pub(super) fn banners(
    report: &feed::Report,
    game: &Fixture,
    sides: Option<&[Lineup; 2]>,
    lang: &I18n,
) -> Vec<(Scene, u64)> {
    let formation = lang.t("match-formation");
    let lineup = lang.t("match-lineup");
    let unknown = lang.t("match-unknown");
    let mut formations = Vec::new();
    let mut lineups = Vec::new();
    let size = report.size.unwrap_or((64, 16));
    for (index, (team, club)) in [(&game.home, &game.home_id), (&game.away, &game.away_id)]
        .into_iter()
        .enumerate()
    {
        let banner = |name, text: String, speed| {
            let settings = json!({
                "team": team, "away": index == 1, "club_id": club,
                "cards": [{"role": "info", "name": ""}], "card_ms": 0,
                "ticker_parts": [{"art": "badge"}, text]
            });
            let mut scene = Scene {
                name,
                layers: vec![Layer::new(cards::ID, settings)],
            };
            report.lettering.apply(&mut scene);
            crate::football::art::decorate(&mut scene);
            let settings = &mut scene.layers[0].settings;
            let pass = cards::ticker_pass_ms(settings, speed, size).unwrap_or(1500);
            settings["duration_ms"] = pass.into();
            (scene, pass + 280)
        };
        let side = sides.map(|s| &s[index]);
        let shape = side
            .map(|s| s.formation.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(&unknown);
        formations.push(banner(
            format!("{formation} · {team}"),
            format!(" {team} · {formation} {shape}"),
            350,
        ));
        let mut group = format!(" {team} · {lineup} ");
        let mut group_index = 0;
        let mut next = |text| {
            group_index += 1;
            let title = format!("{lineup} · {team} · {group_index}");
            lineups.push(banner(title, text, 330));
        };
        let mut count = 0;
        for player in side
            .into_iter()
            .flat_map(|s| &s.starters)
            .filter(|p| !p.name.trim().is_empty())
            .take(11)
        {
            let label = if player.number.is_empty() {
                player.name.clone()
            } else {
                format!("{}: {}", player.number, player.name)
            };
            // Four valid 80-character names can exceed the banner renderer's 280-character limit.
            if count == 4 || group.chars().count() + 5 + label.chars().count() > 280 {
                next(group);
                group = " ".into();
                count = 0;
            }
            if count > 0 {
                group.push_str("  ·  ");
            }
            group.push_str(&label);
            count += 1;
        }
        if count == 0 {
            group.push_str(&unknown);
        }
        next(group);
    }
    formations.extend(lineups);
    formations
}
