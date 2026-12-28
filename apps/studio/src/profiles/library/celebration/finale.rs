use super::{particles, scene};
use pixel_core::{Layer, Registry, Scene};
use pixel_show::Project;
use pixel_sources::art::{Clip, Frame};
use pixel_timeline::{Cue, Playlist, Target};
use serde_json::json;
use std::sync::LazyLock;

const CYCLE_MS: u64 = 6_000;
const STEP_MS: usize = 100;

pub(super) fn add(doc: &mut Project, size: Option<(u32, u32)>) {
    static WIDE: LazyLock<[Scene; 3]> = LazyLock::new(|| scenes(Some((64, 16))));
    static SQUARE: LazyLock<[Scene; 3]> = LazyLock::new(|| scenes(Some((32, 32))));
    let scenes = match size {
        Some((64, 16)) => WIDE.clone(),
        Some((32, 32)) => SQUARE.clone(),
        _ => scenes(None),
    };
    let mut finale = Playlist {
        looped: true,
        ..Default::default()
    };
    for (scene, cycles) in scenes.into_iter().zip([3, 1, 2]) {
        let (duration_ms, repeats) = if scene.layers[0].kind == "pixel-art" {
            (CYCLE_MS, cycles)
        } else {
            (CYCLE_MS * cycles as u64, 1)
        };
        let id = doc.insert_scene(scene);
        finale.items.extend(std::iter::repeat_n(
            Cue {
                target: Target::Scene(id),
                duration_ms,
            },
            repeats,
        ));
    }
    doc.playlists.insert("Fireworks".into(), finale);
}

fn scenes(size: Option<(u32, u32)>) -> [Scene; 3] {
    let mut registry = Registry::default();
    let size = size.filter(|_| pixel_sources::register(&mut registry).is_ok());
    [
        ("Skyline", "fireworks", 100, 5_000),
        ("Stardust", "stars", 150, 4_000),
        ("Grand finale", "fireworks", 210, 6_500),
    ]
    .map(|(title, effect, density, budget)| {
        let mut original = particles(effect, density, 100);
        let mut layers = vec![];
        if let Some(clip) = size.and_then(|size| bake(&registry, size, &original, budget)) {
            layers.push(Layer::new(
                "pixel-art",
                json!({"clip":clip.encode().to_string(), "repeat":true}),
            ));
            original.visible = false;
        }
        layers.push(original);
        scene(title, layers)
    })
}

fn bake(registry: &Registry, size: (u32, u32), layer: &Layer, budget: usize) -> Option<Clip> {
    let source = registry.prepare(&layer.kind, &layer.settings, size).ok()?;
    if source.loop_duration_ms() != Some(CYCLE_MS) {
        return None;
    }
    let mut histogram = [0usize; 256];
    let mut samples = Vec::new();
    for ms in (0..CYCLE_MS).step_by(STEP_MS) {
        let mut pixels = vec![[0; 4]; (size.0 * size.1) as usize];
        source.paint(ms, &mut pixels);
        for &[_, _, _, a] in &pixels {
            histogram[a as usize] += 1;
        }
        samples.push(pixels);
    }

    // One cutoff across the cycle preserves the timing of fades while bounding an hour of inserts.
    let mut count = 0;
    let cutoff = (1..=255)
        .rev()
        .find(|&a| {
            count += histogram[a];
            count > budget
        })
        .unwrap_or(0);
    if cutoff == 255 {
        return None;
    }
    // Scale each surviving hue to 15 brightness levels for a single GIF palette.
    let scale = |a: u8| {
        let value = usize::from(a).saturating_sub(cutoff) * 255 / (255 - cutoff);
        ((value + 8) / 17 * 17) as u8
    };
    let frames = samples
        .into_iter()
        .map(|pixels| Frame {
            ms: STEP_MS as u32,
            pixels: pixels
                .into_iter()
                .enumerate()
                .filter_map(|(i, [r, g, b, a])| {
                    let alpha = scale(a);
                    (alpha > 0).then_some((i as u32, [r, g, b, alpha]))
                })
                .collect(),
        })
        .collect();
    Some(Clip {
        width: size.0,
        height: size.1,
        frames,
    })
}

#[cfg(test)]
mod tests;
