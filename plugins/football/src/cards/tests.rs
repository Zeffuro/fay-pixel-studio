use super::*;
use crate::{
    graphics::{BLACK, Pixel},
    live::Fixture,
};
use image::{Rgba, RgbaImage};
use pixel_core::{Registry, Source};

#[test]
fn square_period_and_allowance_fit_without_moving() {
    let size = (32, 32);
    let mut previous = None;
    for title in ["1H +4m", "2H +4m", "2H +9m", "ET1 +2m"] {
        let scene = info(&game(), false, title, "90+7'", 3200);
        let source = prepare(&scene.layers[0].settings, size).unwrap();
        let start = frame(&*source, size, 0);
        assert_eq!(start, frame(&*source, size, 3199), "{title}");
        assert_ne!(previous.as_ref(), Some(&start));
        previous = Some(start);
    }
}

fn game() -> Match {
    Match {
        game: Fixture {
            home: "FEY".into(),
            away: "AZ".into(),
            home_id: "142".into(),
            away_id: "194".into(),
            ..Default::default()
        },
        players: vec![
            Player {
                id: "7".into(),
                name: "R. van Persie".into(),
                jersey: "32".into(),
                position: "FW".into(),
                ..Default::default()
            },
            Player {
                id: "8".into(),
                name: "J. van der Meer".into(),
                jersey: "10".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

fn play(kind: Kind) -> Event {
    Event {
        kind,
        clock: "74'".into(),
        player_id: "7".into(),
        score: (kind == Kind::Goal).then_some([2, 1]),
        ..Default::default()
    }
}

fn frame(source: &dyn Source, size: (u32, u32), ms: u64) -> Vec<Pixel> {
    let mut pixels = vec![[0; 4]; (size.0 * size.1) as usize];
    source.paint(ms, &mut pixels);
    pixels
}

#[test]
fn substitution_renders_out_then_in_and_holds_the_final_frame() {
    let mut sub = play(Kind::Substitution);
    sub.second_id = "8".into();
    let scene = event(&game(), &sub, 3600);
    let s = &scene.layers[0].settings;
    assert_eq!(s["club_id"], "142");
    assert_eq!(s["cards"][0]["player_id"], "8");
    assert_eq!(s["cards"][0]["number"], "10");
    assert_eq!(s["cards"][1]["player_id"], "7");
    assert_eq!(s["cards"][1]["number"], "32");
    for dims in [(64, 16), (32, 32), (16, 64)] {
        let src = prepare(s, dims).unwrap();
        let out = frame(&*src, dims, 1799);
        let incoming = frame(&*src, dims, 1800);
        assert!(out.contains(&[255, 58, 64, 255]));
        assert!(incoming.contains(&[70, 255, 144, 255]));
        assert_eq!(frame(&*src, dims, 3599), frame(&*src, dims, u64::MAX));
    }
}

#[test]
fn secondary_helpers_resolve_names_but_do_not_repeat_the_scorer() {
    let mut goal = play(Kind::Goal);
    goal.assist = "J. van der Meer".into();
    let build = |e: &Event| event(&game(), e, 2400).layers.remove(0).settings;
    let s = build(&goal);
    assert_eq!(s["cards"][0]["label"], "2-1");
    assert_eq!(s["cards"][1]["role"], "assist");
    assert_eq!(s["cards"][1]["player_id"], "8");
    goal.second_id = goal.player_id.clone();
    assert_eq!(build(&goal)["cards"].as_array().unwrap().len(), 1);
    goal.player = "Unknown".into();
    goal.player_id = "15".into();
    assert_eq!(build(&goal)["cards"][0]["player_id"], "15");
}

#[test]
fn portrait_crops_empty_padding_and_is_saved_in_the_scene() {
    let mut photo = RgbaImage::new(32, 32);
    assert!(encode(&photo).is_none());
    for x in 2..6 {
        for y in 1..9 {
            photo.put_pixel(x, y, Rgba([100, 240, 40, 128]));
        }
    }
    let mut s = player(&game(), &game().players[0], 2000)
        .layers
        .remove(0)
        .settings;
    let draw = |s: &Value| frame(&*prepare(s, (64, 16)).unwrap(), (64, 16), 0);
    let shirt = draw(&s);
    s["cards"][0]["portrait"] = "broken".into();
    assert_eq!(shirt, draw(&s));
    s["cards"][0]["portrait"] = encode(&photo).unwrap().into();
    let rendered = draw(&s);
    for row in rendered.chunks(64) {
        assert_eq!(row[3], BLACK);
        assert_eq!(row[4], [50, 120, 20, 255]);
        assert_eq!(row[11], [50, 120, 20, 255]);
        assert_eq!(row[12], BLACK);
    }
    assert_eq!(
        draw(&serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap()),
        rendered
    );
}

#[test]
fn badges_keep_aspect_and_extra_time_has_its_own_tint() {
    let mut settings = json!({
        "home_badge": encode(&RgbaImage::from_pixel(32, 32, Rgba([18, 37, 44, 255]))),
        "away_badge": encode(&RgbaImage::from_pixel(32, 32, Rgba([64, 123, 4, 255]))),
        "clock": "102'",
        "period": 3,
        "extra_color": [7, 9, 13]
    });
    for (w, h) in [(96, 16), (16, 96), (32, 32)] {
        let board = crate::prepare(&settings, (w, h)).unwrap();
        let p = frame(&*board, (w, h), 0);
        assert_eq!(p.iter().filter(|&&c| c == [18, 37, 44, 255]).count(), 256);
        assert_eq!(p.iter().filter(|&&c| c == [64, 123, 4, 255]).count(), 256);
        assert!(p.contains(&[7, 9, 13, 255]));
    }
    settings["period"] = json!(2);
    assert!(
        !frame(&*crate::prepare(&settings, (64, 16)).unwrap(), (64, 16), 0)
            .contains(&[7, 9, 13, 255])
    );
}

#[test]
fn badge_abbreviations_and_player_descenders_retain_every_lit_pixel() {
    let settings = json!({"home": "FEY", "away": "AZ"});
    let board = crate::prepare(&settings, (64, 16)).unwrap();
    let pixels = frame(&*board, (64, 16), 0);
    for (x, name) in [(0, "FEY"), (48, "AZ")] {
        let (_, _, mask) = pixel_sources::tiny5(name);
        let text_pixels = pixels
            .chunks(64)
            .skip(4)
            .take(6)
            .flat_map(|row| &row[x..x + 16])
            .filter(|&&c| c == [255; 4])
            .count();
        assert_eq!(text_pixels, mask.iter().filter(|&&a| a == 255).count());
        assert!(text_pixels > 0);
    }

    let photo = encode(&RgbaImage::from_pixel(16, 16, Rgba([50, 100, 25, 255])));
    let s = json!({
        "cards": [{"name": "Ágy", "role": "player", "portrait": photo, "number": "5"}]
    });
    let (width, height, mask) = pixel_sources::tiny5("Ágy");
    for (w, h, top) in [(64, 16, 7), (32, 32, 21), (16, 64, 48)] {
        let src = prepare(&s, (w, h)).unwrap();
        let p = frame(&*src, (w, h), 0);
        let scale = ((if w == 64 { 47 } else { w }) / width).min((h - top) / height);
        assert!(scale > 0, "{w}x{h} needs {width}x{height}");
        let white = p[(top * w) as usize..]
            .iter()
            .filter(|&&c| c == [255; 4])
            .count();
        let expected = mask.iter().filter(|&&a| a == 255).count() * scale.pow(2) as usize;
        assert_eq!(white, expected);
    }
}

#[test]
fn full_name_scrolls_without_moving_the_shirt_or_header() {
    let mut s = player(&game(), &game().players[1], 2400)
        .layers
        .remove(0)
        .settings;
    s["name_style"] = "full".into();
    let size = (64, 16);
    let src = prepare(&s, size).unwrap();
    let first = frame(&*src, size, 0);
    assert_eq!(first, frame(&*src, size, 300));
    let end = frame(&*src, size, 2300);
    assert_ne!(first, end);
    assert_eq!(first[..512], end[..512]);
    for (a, b) in first.chunks(64).zip(end.chunks(64)) {
        assert_eq!(a[..16], b[..16]);
    }
    s["cards"][0]["name"] = "x".repeat(181).into();
    assert!(prepare(&s, size).is_err());
    assert!(prepare(&json!({"cards": []}), size).is_err());
}

#[test]
fn event_frames_fit_wide_square_and_rotated_panels() {
    let mut registry = Registry::default();
    crate::register(&mut registry).unwrap();
    let mut sheet = RgbaImage::from_pixel(151, 144, Rgba([22, 25, 32, 255]));
    let m = game();
    let mut cases = vec![
        Scene {
            name: "Score".into(),
            layers: vec![Layer::new(
                "football.scoreboard",
                json!({
                    "home": "FEY",
                    "away": "AZ",
                    "clock": "90+3'",
                    "home_color": [248, 41, 61]
                }),
            )],
        },
        player(&m, &m.players[0], 2400),
    ];
    for kind in [
        Kind::Goal,
        Kind::Yellow,
        Kind::Red,
        Kind::Substitution,
        Kind::Var,
        Kind::Miss,
    ] {
        let mut e = play(kind);
        if kind == Kind::Substitution {
            e.second_id = "8".into()
        }
        cases.push(event(&m, &e, 2400));
    }
    for (index, scene) in cases.iter().enumerate() {
        let layer = &scene.layers[0];
        for size in [(64, 16), (32, 32), (16, 64), (1, 1), (2, 9), (28, 8)] {
            let src = registry
                .prepare(&layer.kind, &layer.settings, size)
                .unwrap();
            let rendered = frame(&*src, size, 0);
            assert!(rendered.iter().all(|c| c[3] == 255));
            let (w, h) = size;
            if w * h < 1024 {
                continue;
            }
            assert!(rendered.iter().any(|&p| p != BLACK));
            let i = index as u32;
            let (x, y) = match w {
                64 => (1, 1 + i * 18),
                32 if i < 4 => (67, 1 + i * 36),
                16 if i < 4 => (103 + (i / 2) * 22, 1 + (i % 2) * 72),
                _ => continue,
            };
            for (p, cell) in rendered.into_iter().enumerate() {
                sheet.put_pixel(x + p as u32 % w, y + p as u32 / w, Rgba(cell));
            }
        }
    }
    if let Some(path) = std::env::var_os("FAY_FOOTBALL_SHEET") {
        image::imageops::resize(
            &sheet,
            151 * 8,
            144 * 8,
            image::imageops::FilterType::Nearest,
        )
        .save(path)
        .unwrap();
    }
}
