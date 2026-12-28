use super::super::{Celebration, Scope};
use super::*;
use crate::profiles::package;
use anyhow::Result;
use image::{AnimationDecoder, codecs::gif::GifDecoder};
use pixel_bk_light::{
    animation::encode,
    memory::{Fingerprint, Memory},
};
use pixel_show::{playback::SlotPlan, sample};
use std::io::Cursor;

#[test]
fn finale_reuses_three_looping_panel_gifs() -> Result<()> {
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    for size in [(64, 16), (32, 32)] {
        let dir = tempfile::tempdir()?;
        let (doc, scope) = Celebration::default().pack("finale", size, 2027);
        let (mut doc, _) = package::decode(&package::encode(&doc, &scope)?, dir.path())?;
        assert_eq!(doc.selected, "Fireworks");
        doc.panels[0].brightness = 100;
        let wall = doc.wall()?;
        let seq = doc.sequence()?;
        assert!(seq.looped());
        assert_eq!(seq.duration_ms(), 36_000);
        let mut keys = vec![];
        for cue in seq.items() {
            let scene = &doc.scenes[&cue.scene_id];
            assert_eq!(scene.layers[0].kind, "pixel-art");
            assert_eq!(scene.layers[1].kind, "particles");
            assert!(!scene.layers[1].visible);
            let ready = doc.prepare(&registry, &cue.scene_id)?;
            assert_eq!(ready.loop_duration_ms(), Some(cue.duration_ms));
            let samples = sample(&ready, &wall, cue.duration_ms)?;
            let upload = encode(&samples)?;
            assert!(upload.data.len() < 16 * 1024);
            keys.push(Fingerprint::of(&upload));
            assert!(upload.data.windows(11).any(|s| s == b"NETSCAPE2.0"));
            let frames = GifDecoder::new(Cursor::new(&upload.data))?
                .into_frames()
                .collect_frames()?;
            assert_eq!(frames.len(), 60);
            assert_ne!(samples.first(), samples.last());
            for (frame, (wire, _)) in frames.iter().zip(samples) {
                assert_eq!(frame.delay().numer_denom_ms(), (100, 1));
                assert_eq!(frame.buffer().dimensions(), size);
                assert!(wire.pixels.iter().filter(|&&p| p != [0; 3]).count() >= 10);
                assert!(wire.pixels.as_flattened().iter().any(|&v| v >= 128));
                for (p, [r, g, b]) in frame.buffer().pixels().zip(wire.pixels) {
                    assert_eq!(p.0, [r, g, b, 255]);
                }
            }
        }
        let mut memory = Memory::open(dir.path(), "finale", 3)?;
        let (layout, _) = memory.allocate_loop(&keys, &[], false);
        assert_eq!(layout.order, [1, 1, 1, 2, 3, 3]);
        assert_eq!(layout.changes, [0, 3, 4]);
        memory.seed_once(&[keys[0], keys[3], keys[4]])?;
        let (reused, _) = memory.allocate_loop(&keys, &[], false);
        assert_eq!(reused.order, layout.order);
        assert!(reused.changes.is_empty());
        SlotPlan::recall(reused.order).check(&doc)?;
    }
    Ok(())
}

#[test]
fn longest_finale_fits_the_calendar_queue() -> Result<()> {
    let settings = Celebration {
        minutes: 60,
        ..Default::default()
    };
    for size in [(64, 16), (32, 32)] {
        let doc = settings.build(size, 2027);
        let rows = doc.compile_rows([&doc.schedule.calendar[0].cue]);
        assert!(rows.errors.is_empty());
        let inserts = doc.inserts(rows)?;
        assert_eq!(inserts.len(), 606);
        assert!(
            inserts[6..]
                .iter()
                .all(|i| i.duration_ms == CYCLE_MS && i.scene.layers[0].kind == "pixel-art")
        );
    }
    Ok(())
}

#[test]
fn opting_out_and_other_sizes_preserve_the_original_live_cues() {
    for (size, panel_loops) in [((128, 32), true), ((64, 16), false), ((32, 32), false)] {
        let settings = Celebration {
            panel_loops,
            ..Default::default()
        };
        let doc = settings.build(size, 2027);
        let cues = &doc.playlists["Fireworks"].items;
        assert_eq!(
            cues.iter().map(|cue| cue.duration_ms).collect::<Vec<_>>(),
            [18_000, 6_000, 12_000]
        );
        for cue in cues {
            let Target::Scene(id) = &cue.target else {
                panic!("expected scene")
            };
            let layers = &doc.scenes[id].layers;
            assert_eq!(layers.len(), 1);
            assert_eq!(layers[0].kind, "particles");
            assert!(layers[0].visible);
        }
    }
    let (doc, Scope::Scene(id)) = Celebration::default().pack("fireworks", (64, 16), 2027) else {
        panic!("expected scene")
    };
    assert_eq!(doc.scenes[&id].layers, [particles("fireworks", 100, 100)]);
}
