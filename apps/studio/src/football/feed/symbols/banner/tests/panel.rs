use super::*;
use pixel_core::{Canvas, NativeText, Registry, TextTile};
use pixel_outputs::{ClipOutput, Output, Panel, Wall, WireFrame};
use pixel_show::{
    Project,
    playback::{Playback, SlotPlan},
};
use std::{
    sync::{Arc, mpsc},
    time::Duration,
};

fn registry() -> Registry {
    let mut reg = Registry::default();
    pixel_football::register(&mut reg).unwrap();
    pixel_sources::register(&mut reg).unwrap();
    reg
}

fn example() -> Presentation {
    Presentation {
        mode: Mode::Ticker,
        panel_banner: true,
        speed: 50,
        ..Default::default()
    }
}

fn goal(p: &Presentation, template: &str, right: bool, live: bool) -> Interrupt {
    let e = Event {
        kind: Kind::Goal,
        player: "Lee".into(),
        score: Some([1, 0]),
        ..Default::default()
    };
    let mut styles = Styles::default();
    styles.0.insert(
        "goal".into(),
        Style {
            template: template.into(),
            right,
            banner_color: Some([128, 200, 76]),
            ..Default::default()
        },
    );
    let mut cue = p.cue(&styles, &Match::default(), &e, [1, 0], 3500, live);
    let v = &mut cue.scene.layers[0].settings;
    let art =
        |rgba| cards::encode(&image::RgbaImage::from_pixel(16, 16, image::Rgba(rgba))).unwrap();
    v["badge"] = art([210, 100, 44, 255]).into();
    v["cards"][0]["portrait"] = art([60, 126, 222, 255]).into();
    cue
}

const MIXED: &str = "{badge}{gap:3}{player}{portrait}";

#[test]
fn formatted_live_and_replay_fields_reach_the_same_frames_and_panel_tiles() -> anyhow::Result<()> {
    let reg = registry();
    let wall = Project::default().wall()?;
    for dims in [(64, 16), (32, 32)] {
        let p = Presentation {
            size: Some(dims),
            ..example()
        };
        for live in [true, false] {
            let first = goal(
                &p,
                "{clublogo}{leeg:80}{{{scorethuis:02d}}}{gap:0}{speler:.2}",
                false,
                live,
            );
            let second = goal(&p, "{badge}{gap:80}{{01}}Le", false, live);
            assert_eq!(
                first.scene.layers[0].settings["ticker_parts"],
                serde_json::json!([{"art": "badge"}, {"gap": 80}, "{01}Le"])
            );
            assert_eq!(first.duration_ms, second.duration_ms);
            let a = first.scene.prepare(&reg, dims)?;
            let b = second.scene.prepare(&reg, dims)?;
            if dims == (64, 16) {
                let packet = |text| pixel_bk_light::text_packet(&text).unwrap();
                let a = wall.timed_text(&a, Some(first.duration_ms)).unwrap();
                let b = wall.timed_text(&b, Some(second.duration_ms)).unwrap();
                assert_eq!(packet(a), packet(b));
            }
            let (mut left, mut right) = (Canvas::default(), Canvas::default());
            let mut seen = false;
            for frame in 0..=100 {
                let time = first.duration_ms * frame / 100;
                a.render(time, &mut left);
                b.render(time, &mut right);
                assert_eq!(left.rgb, right.rgb);
                seen |= left.rgb.iter().any(|&p| p != [0; 3]);
            }
            assert!(seen);
        }
    }
    Ok(())
}

#[test]
fn panel_banner_matches_preview_width_colors_and_clear_time() -> anyhow::Result<()> {
    let reg = registry();
    let p: Presentation = ron::from_str(&ron::to_string(&example())?)?;
    assert!(p.prefers_panel());
    let wall = Project::default().wall()?;
    for live in [true, false] {
        let cue = goal(&p, MIXED, false, live);
        let scene = cue.scene.prepare(&reg, wall.size())?;
        let native = wall.timed_text(&scene, Some(cue.duration_ms)).unwrap();
        assert_eq!(native.foreground, [64, 100, 38]);
        assert_eq!(native.speed, 100);
        let [TextTile::Image(badge), tail @ ..] = native.tiles.as_slice() else {
            panic!()
        };
        assert_eq!(badge[0], [105, 50, 22]);
        let split = tail
            .iter()
            .position(|t| matches!(t, TextTile::Image(_)))
            .unwrap();
        let TextTile::Image(portrait) = &tail[split] else {
            panic!()
        };
        assert_eq!(portrait[0], [30, 63, 111]);
        assert!(
            tail[..split]
                .iter()
                .any(|t| matches!(t, TextTile::Glyph(g) if g != &[0; 16]))
        );
        assert!(tail[split + 1..].len() >= 48);
        assert!(
            tail[split + 1..]
                .iter()
                .all(|t| matches!(t, TextTile::Glyph(g) if g == &[0; 16]))
        );
        let width = (32 + split * 8) as u64;
        assert_eq!(cue.duration_ms, (64 + width) * 20 + 240);
        let mut canvas = Canvas::default();
        for (ms, color) in [
            (0, [0; 3]),
            (1280, [210, 100, 44]),
            ((64 + width - 1) * 20, [60, 126, 222]),
        ] {
            scene.render(ms, &mut canvas);
            assert_eq!(canvas.rgb[0], color);
        }
        for ms in [
            cue.duration_ms - 240,
            cue.duration_ms - 1,
            2 * cue.duration_ms,
        ] {
            scene.render(ms, &mut canvas);
            assert!(canvas.rgb.iter().all(|&px| px == [0; 3]));
        }
        let packet = pixel_bk_light::text_packet(&native)?;
        assert_eq!(packet[29], 8);
        let length = u16::from_le_bytes([packet[30], packet[31]]) as usize;
        let rgb = image::load_from_memory(&packet[33..33 + length])?.to_rgb8();
        for (actual, expected) in rgb.get_pixel(8, 8).0.into_iter().zip(badge[0]) {
            assert!(actual.abs_diff(expected) <= 3);
        }
        assert!(wall.timed_text(&scene, None).is_none());
        assert!(wall.timed_text(&scene, Some(cue.duration_ms - 1)).is_none());
        let mut rotated = Panel::new("one", 0, 64, 16);
        rotated.rotation = 180;
        assert!(
            Wall::new(vec![rotated])
                .unwrap()
                .native_text(&scene)
                .is_none()
        );
        let pair = Wall::new(vec![
            Panel::new("one", 0, 32, 16),
            Panel::new("two", 1, 32, 16),
        ])
        .unwrap();
        assert!(pair.native_text(&scene).is_none());
    }
    Ok(())
}

#[test]
fn panel_banner_rejects_unsupported_layouts_and_timing() -> anyhow::Result<()> {
    let reg = registry();
    let old: Presentation = ron::from_str("(mode:Ticker)")?;
    let slow = Presentation {
        speed: 12,
        ..example()
    };
    let long = format!("{{badge}}{}", "W".repeat(26));
    let huge = "{portrait}".repeat(17);
    for cue in [
        goal(&old, MIXED, false, true),
        goal(&example(), MIXED, true, true),
        goal(&example(), "{player}", false, true),
        goal(
            &Presentation {
                mode: Mode::Both,
                ..example()
            },
            MIXED,
            false,
            true,
        ),
        goal(
            &Presentation {
                speed: 51,
                ..example()
            },
            MIXED,
            false,
            true,
        ),
        goal(&slow, &long, false, true),
        goal(&example(), &huge, false, false),
    ] {
        let scene = cue.scene.prepare(&reg, (64, 16))?;
        assert!(
            scene.native_text().is_none(),
            "{:?}",
            cue.scene.layers[0].settings["ticker"]
        );
        let mut frame = Canvas::default();
        assert!((1..20).any(|i| {
            scene.render(i * cue.duration_ms / 20, &mut frame);
            frame.rgb.iter().any(|p| *p != [0; 3])
        }));
    }
    let mut cue = goal(&slow, &long, false, false);
    assert!(cue.duration_ms > 10_000);
    assert!(cue.scene.prepare(&reg, (64, 16))?.native_text().is_some());
    assert!(cue.scene.prepare(&reg, (32, 32))?.native_text().is_none());
    cue.scene.layers[0].settings["duration_ms"] = (cue.duration_ms / 2).into();
    assert!(cue.scene.prepare(&reg, (64, 16))?.native_text().is_none());
    Ok(())
}

struct Display {
    inline: bool,
    log: mpsc::Sender<&'static str>,
}

impl Output for Display {
    fn send(&mut self, _: &WireFrame) -> Result<(), String> {
        self.log.send("frame").unwrap();
        Ok(())
    }
}

impl ClipOutput for Display {
    fn supports_inline_images(&self) -> bool {
        self.inline
    }
    fn supports_text(&self) -> bool {
        true
    }
    fn send_text(&mut self, text: &NativeText) -> Result<(), String> {
        assert!(self.inline && text.has_images());
        pixel_bk_light::text_packet(text).unwrap();
        self.log.send("text").unwrap();
        Ok(())
    }
    fn fits_once(&self, _: &[(WireFrame, u16)]) -> bool {
        true
    }
    fn play_once(&mut self, frames: &[(WireFrame, u16)]) -> Result<(), String> {
        assert!(frames.last().unwrap().0.pixels.iter().all(|&p| p == [0; 3]));
        self.log.send("once").unwrap();
        Ok(())
    }
    fn send_clip(&mut self, _: &[(WireFrame, u16)]) -> Result<(), String> {
        self.log.send("clip").unwrap();
        Ok(())
    }
    fn play_slots(&mut self, _: &[u8]) -> Result<(), String> {
        self.log.send("slots").unwrap();
        Ok(())
    }
}

#[test]
fn panel_banner_dispatches_once_and_recalls_playlist_after_interrupt() -> anyhow::Result<()> {
    for inline in [false, true] {
        let player = Playback::new(Arc::new(registry()));
        let mut doc = Project::default();
        doc.add_scene(
            Scene {
                name: "Base".into(),
                layers: vec![pixel_core::Layer::new(
                    "solid",
                    serde_json::json!({"color": [200, 50, 0]}),
                )],
            },
            750,
        );
        doc.playlist_mut().looped = true;
        let (log, rx) = mpsc::channel();
        let next = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
        player.play_slots(
            doc,
            Box::new(Display { inline, log }),
            SlotPlan::recall(vec![4]),
        )?;
        assert_eq!(next(), "slots");
        assert!(player.interrupt(goal(&example(), MIXED, false, true)));
        assert_eq!(next(), if inline { "text" } else { "once" });
        let resume = next();
        if resume == "clip" {
            assert_eq!(next(), "slots");
        } else {
            assert_eq!(resume, "slots");
        }
        assert_eq!(player.status().slot_writes, 0);
        player.stop();
    }
    Ok(())
}

#[test]
fn panel_banner_playlist_uses_whole_run_then_falls_back_on_seek() -> anyhow::Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let mut doc = Project::default();
    let cue = goal(
        &Presentation {
            speed: 12,
            ..example()
        },
        MIXED,
        false,
        false,
    );
    doc.add_scene(cue.scene, cue.duration_ms);
    assert!(cue.duration_ms > 10_000);
    let (log, rx) = mpsc::channel();
    player.play_clips(doc, Box::new(Display { inline: true, log }))?;
    assert_eq!(rx.recv_timeout(Duration::from_secs(3))?, "text");
    player.seek(0, cue.duration_ms - 3000);
    assert_eq!(rx.recv_timeout(Duration::from_secs(3))?, "once");
    player.stop();
    Ok(())
}
