use anyhow::Result;
use image::{AnimationDecoder, ImageDecoder, codecs::gif::GifDecoder};
use pixel_bk_light::animation::{encode, encode_once};
use pixel_core::{Canvas, Layer, Registry, Scene};
use pixel_show::{Project, sample_temporary};
use serde_json::json;
use std::io::Cursor;

#[test]
fn single_pass_ticker_rotates_the_whole_clip_and_stays_black_after_exit() -> Result<()> {
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    for (width, height, rotation) in [(64, 16, 0), (32, 32, 90), (64, 16, 90), (64, 16, 270)] {
        let mut project = Project::default();
        let panel = &mut project.panels[0];
        (panel.width, panel.height, panel.rotation, panel.brightness) =
            (width, height, rotation, 100);
        let wall = project.wall()?;
        let portrait = wall.size().0 == 16;
        let mut scene = Scene {
            name: "Ticker".into(),
            layers: vec![Layer {
                kind: "text".into(),
                settings: json!({
                    "text": if portrait {"FAY"}else{"FAY PIXEL STUDIO"},
                    "font": "tiny5",
                    "ticker": true,
                    "speed": 23,
                    "repeat": false,
                    "color": [255, 0, 0]
                }),
                origin: [0, if portrait { 20 } else { 0 }],
                size: Some((wall.size().0, 16)),
                ..Default::default()
            }],
        };
        let ready = scene.prepare(&registry, wall.size())?;
        assert!(ready.holds_last_frame());
        let ms = ready.suggested_duration_ms().unwrap();
        let frames = sample_temporary(&ready, &wall, 0, ms)?;
        let upload = encode_once(&frames)?;
        assert_eq!(upload.data, encode_once(&frames)?.data);
        assert!(upload.data.len() < 48 * 1024);
        assert!(!upload.data.windows(11).any(|s| s == b"NETSCAPE2.0"));
        let gif = GifDecoder::new(Cursor::new(upload.data))?;
        assert_eq!(gif.dimensions(), (width, height));
        let decoded = gif.into_frames().collect_frames()?;
        assert!(decoded.len() > 3);
        assert_eq!(decoded.len(), frames.len());
        let mut elapsed = 0;
        let mut canvas = Canvas::default();
        for (frame, (_, ticks)) in decoded.iter().zip(&frames) {
            ready.render(elapsed, &mut canvas);
            for (x, y, pixel) in frame.buffer().enumerate_pixels() {
                let i = match rotation {
                    90 => x * height + height - 1 - y,
                    270 => (width - 1 - x) * height + y,
                    _ => y * width + x,
                };
                let [r, g, b] = canvas.rgb[i as usize];
                assert_eq!(pixel.0, [r, g, b, 255]);
            }
            elapsed += u64::from(*ticks) * 10;
        }
        assert!(
            decoded[decoded.len() / 2]
                .buffer()
                .pixels()
                .any(|p| p[0] > 0)
        );
        let end = decoded.last().unwrap();
        assert!(end.buffer().pixels().all(|p| p.0 == [0, 0, 0, 255]));
        let (num, den) = end.delay().numer_denom_ms();
        assert!(num >= 200 * den);
        scene.layers[0].settings["repeat"] = true.into();
        assert!(!scene.prepare(&registry, wall.size())?.holds_last_frame());
    }
    Ok(())
}

#[test]
fn stored_pulse_preserves_opaque_frames_and_two_second_cycle() -> Result<()> {
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    let mut project = Project::default();
    project.panels[0].brightness = 80;
    let wall = project.wall()?;
    let scene = Scene {
        name: "Pulse".into(),
        layers: vec![Layer {
            kind: "pulse".into(),
            settings: registry.get("pulse").unwrap().defaults.clone(),
            ..Default::default()
        }],
    };
    let ready = scene.prepare(&registry, wall.size())?;
    let upload = encode(&pixel_show::sample(&ready, &wall, 2000)?)?;
    let gif = GifDecoder::new(Cursor::new(upload.data))?;
    let mut duration = 0;
    for frame in gif.into_frames() {
        let frame = frame?;
        assert_eq!(frame.buffer().dimensions(), wall.size());
        assert!(frame.buffer().pixels().all(|p| p[3] == 255));
        assert!(frame.buffer().pixels().any(|p| p.0[0..3] != [0; 3]));
        let (num, den) = frame.delay().numer_denom_ms();
        assert_eq!(num % (den * 50), 0);
        duration += num / den;
    }
    assert_eq!(duration, 2000);
    Ok(())
}

#[test]
fn pixel_layer_matches_the_decoded_panel_gif_at_frame_and_loop_boundaries() -> Result<()> {
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    let mut project = Project::default();
    project.panels[0].brightness = 100;
    let wall = project.wall()?;
    let clip = json!({
        "size": [64, 16], "colors": ["#ff0000", "#00ff00"],
        "frames": [[150, [[0, 0]]], [300, [[1, 1]]]]
    });
    let scene = Scene {
        name: "Pixels".into(),
        layers: vec![Layer::new(
            "pixel-art",
            json!({"repeat": true, "clip": clip.to_string()}),
        )],
    };
    let ready = scene.prepare(&registry, wall.size())?;
    assert_eq!(ready.loop_duration_ms(), Some(450));
    let upload = encode(&pixel_show::sample(&ready, &wall, 450)?)?;
    assert_eq!(upload.kind, pixel_bk_light::act1025::Kind::Gif);
    let gif = GifDecoder::new(Cursor::new(upload.data))?;
    assert_eq!(gif.dimensions(), (64, 16));
    let frames = gif.into_frames().collect_frames()?;
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].delay().numer_denom_ms(), (150, 1));
    assert_eq!(frames[1].delay().numer_denom_ms(), (300, 1));
    let mut canvas = Canvas::default();
    for (ms, index) in [(0, 0), (149, 0), (150, 1), (449, 1), (450, 0)] {
        ready.render(ms, &mut canvas);
        let mut expected = [[0; 3]; 1024];
        expected[index] = [[255, 0, 0], [0, 255, 0]][index];
        assert_eq!(canvas.rgb, expected, "at {ms} ms");
        for (pixel, [r, g, b]) in frames[index].buffer().pixels().zip(expected) {
            assert_eq!(pixel.0, [r, g, b, 255], "at {ms} ms");
        }
    }
    Ok(())
}
