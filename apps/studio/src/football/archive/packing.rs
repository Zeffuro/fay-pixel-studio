use pixel_core::Registry;
use pixel_football::cards;
use pixel_show::playback::Interrupt;
use serde_json::Value;

fn stationary(cue: &Interrupt, registry: &Registry, size: (u32, u32)) -> bool {
    let [layer] = cue.scene.layers.as_slice() else {
        return false;
    };
    let settings = &layer.settings;
    cue.slot.is_none()
        && layer.kind == cards::ID
        && settings["cards"]
            .as_array()
            .is_some_and(|cards| cards.len() == 1 && cards[0]["role"] == "player")
        && (100..=5000).contains(&cue.duration_ms)
        && cue.duration_ms.is_multiple_of(50)
        && cue
            .scene
            .prepare(registry, size)
            .is_ok_and(|s| !s.animated())
}

// Only group fixed player cards at exact panel sample boundaries. Preview and saved cues stay independent.
pub(super) fn pack(clips: &[Interrupt], registry: &Registry, size: (u32, u32)) -> Vec<Interrupt> {
    let mut result = Vec::new();
    let mut pending = clips.iter().peekable();
    while let Some(first) = pending.next() {
        let mut group = first.clone();
        if stationary(first, registry, size) {
            let layer = &first.scene.layers[0];
            for _ in 1..4 {
                let Some(next) = pending.next_if(|next| {
                    if first.duration_ms != next.duration_ms
                        || group.duration_ms + next.duration_ms > 10_000
                        || !stationary(next, registry, size)
                    {
                        return false;
                    }
                    let mut comparable = next.scene.layers[0].clone();
                    comparable.settings["cards"] = layer.settings["cards"].clone();
                    comparable == *layer
                }) else {
                    break;
                };
                let settings = &mut group.scene.layers[0].settings;
                let card = &next.scene.layers[0].settings["cards"][0];
                settings["cards"].as_array_mut().unwrap().push(card.clone());
                group.duration_ms += next.duration_ms;
                settings["duration_ms"] = Value::from(group.duration_ms);
                group.scene.name.push_str(", ");
                group.scene.name.push_str(&next.scene.name);
            }
        }
        result.push(group);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::football::archive::replay::{Mode, Options};
    use pixel_football::archive::{Match, Player};
    use pixel_show::Project;

    fn match_data() -> Match {
        let mut m = Match::default();
        m.game.home = "AZ".into();
        m.game.away = "FEY".into();
        for (i, name) in ["Abel", "Cato", "Daan", "Eef", "Sam", "Max", "Jan"]
            .iter()
            .enumerate()
        {
            m.players.push(Player {
                name: name.to_string(),
                starter: true,
                jersey: (i + 1).to_string(),
                away: i >= 5,
                ..Default::default()
            });
        }
        m
    }

    #[test]
    fn both_panel_shapes_show_four_distinct_players_in_order_from_one_file() -> anyhow::Result<()> {
        let mut registry = Registry::default();
        pixel_football::register(&mut registry)?;
        let cues = Options {
            mode: Mode::Lineups,
            speed: 120,
            ..Default::default()
        }
        .build(&match_data());
        for size in [(64, 16), (32, 32)] {
            let mut project = Project::default();
            (project.panels[0].width, project.panels[0].height) = size;
            let wall = project.wall()?;
            let packed = pack(&cues, &registry, size);
            assert_eq!(
                packed.iter().map(|c| c.duration_ms).collect::<Vec<_>>(),
                [8000, 2000, 4000]
            );
            let source = packed[0].scene.prepare(&registry, size)?;
            assert!(source.holds_last_frame());
            let frames = pixel_show::sample(&source, &wall, 8000)?;
            assert_eq!(frames.len(), 4);
            for (frame, original) in frames.iter().zip(&cues) {
                let separate = original.scene.prepare(&registry, size)?;
                assert_eq!(&pixel_show::sample(&separate, &wall, 2000)?[0], frame);
            }
            let upload = pixel_bk_light::animation::encode_once(&frames)?;
            assert!(upload.data.len() < 3000);
        }
        Ok(())
    }

    #[test]
    fn a_scrolling_name_or_nonuniform_timing_cannot_be_merged() -> anyhow::Result<()> {
        let mut registry = Registry::default();
        pixel_football::register(&mut registry)?;
        let mut m = match_data();
        m.players[1].name = "Jan Vansteenbergen".into();
        let mut cues = Options {
            mode: Mode::Lineups,
            ..Default::default()
        }
        .build(&m);
        cues[3].duration_ms = 2101;
        assert!(cues[1].scene.prepare(&registry, (64, 16))?.animated());
        let packed = pack(&cues, &registry, (64, 16));
        assert_eq!(packed.len(), 6);
        for (actual, original) in packed.iter().zip(&cues).take(5) {
            assert_eq!(actual.scene, original.scene);
            assert_eq!(actual.duration_ms, original.duration_ms);
        }
        Ok(())
    }
}
