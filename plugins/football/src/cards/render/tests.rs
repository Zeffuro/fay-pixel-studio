use super::*;
use crate::graphics::encode;
use image::{Rgba, RgbaImage};
use serde_json::json;

const BADGE: Pixel = [21, 33, 72, 255];
const PORTRAIT: Pixel = [92, 48, 7, 255];
const ICON: Pixel = [29, 249, 62, 255];

#[test]
fn square_event_clock_has_a_full_pixel_row_for_every_added_minute_digit() {
    for time in ["90+4", "105", "120+12"] {
        let data = json!({
            "clock": format!("{time}'"),
            "role": "yellow",
            "name": "Lee",
            "label": "YC",
            "number": "23"
        });
        let card = Card::new((32, 32), &json!({}), &data);
        let mut expected = vec![BLACK; 32 * 6];
        digits(&mut expected, 32, (0, 0, 32, 5), time, WHITE);
        assert_eq!(&card.base[..32 * 6], &expected);
        assert!(expected.iter().filter(|p| **p == [255; 4]).count() >= time.len() * 5);
        assert!(card.base[32 * 6..].contains(&[255, 230, 101, 255]));
    }
}

fn settings() -> Value {
    let sprite = |color| encode(&RgbaImage::from_pixel(16, 16, Rgba(color))).unwrap();
    json!({
        "cards": [
            {"role": "out", "name": "Bakker"},
            {"role": "in", "name": "Pröpper", "portrait": sprite(PORTRAIT),
             "icon": [64, 32, 16, 8, 4, 2, 1], "color": [29, 249, 62]}
        ],
        "badge": sprite(BADGE), "ticker": "74' · UIT Bakker · IN Pröpper", "card_ms": 3600
    })
}

fn frame(source: &dyn Source, ms: u64) -> Vec<Pixel> {
    let mut pixels = vec![[0; 4]; 1024];
    source.paint(ms, &mut pixels);
    pixels
}

#[test]
fn banner_suppresses_only_cards_with_a_real_inline_portrait() {
    let mut scene = settings();
    scene["duration_ms"] = 8500.into();
    scene["ticker_parts"] = json!([{"art": "portrait"}]);
    for dims in [(64, 16), (32, 32)] {
        let mut v = scene.clone();
        let both = prepare(&v, dims).unwrap();
        assert!(frame(&*both, 3500).contains(&PORTRAIT));
        v["skip_portrait_cards"] = true.into();
        let one = prepare(&v, dims).unwrap();
        assert_eq!(frame(&*one, 3500), frame(&*both, 0));
        assert!(frame(&*one, 6050).contains(&PORTRAIT));
        v["cards"][0]["portrait"] = v["cards"][1]["portrait"].clone();
        v["ticker_parts"] = json!([{"art": "portrait"}, {"art": "second_portrait"}]);
        let none = prepare(&v, dims).unwrap();
        assert!(frame(&*none, 0).iter().all(|&p| p == BLACK));
        assert!(frame(&*none, 4250).contains(&PORTRAIT));
        v["cards"][1]["portrait"] = Value::Null;
        let shirt = prepare(&v, dims).unwrap();
        assert!(frame(&*shirt, 0).iter().any(|&p| p != BLACK));
        assert!(!frame(&*shirt, 0).contains(&PORTRAIT));
    }
}

#[test]
fn explicit_tiny5_and_unknown_faces_preserve_saved_card_and_banner_frames() {
    let mut scene = settings();
    scene["duration_ms"] = 12000.into();
    for dims in [(64, 16), (32, 32), (16, 64)] {
        let legacy = prepare(&scene, dims).unwrap();
        for font in ["tiny5", "classic", "unknown"] {
            let mut styled = scene.clone();
            styled["player_font"] = font.into();
            styled["banner_font"] = font.into();
            styled["banner_size"] = 0.into();
            assert_eq!(ticker_ms(&scene, 38), ticker_ms(&styled, 38));
            let current = prepare(&styled, dims).unwrap();
            for ms in [0, 1300, 1800, 3599, 3600, 5320, 7800, 11999] {
                assert_eq!(frame(&*legacy, ms), frame(&*current, ms));
            }
        }
    }
}

#[test]
fn player_name_modes_measure_each_candidate_in_the_selected_font() {
    let name = "Robin van der Meer";
    let initial = "R. van der Meer";
    let surname = "van der Meer";
    for &(font, _) in &pixel_sources::CLOCK_FONTS[1..] {
        let px = match font {
            "tiny" => 5,
            "medium" => 7,
            "arcade" => 12,
            _ => 8,
        };
        let full_width = pixel_sources::label_mask(name, font, px).0;
        let initial_width = pixel_sources::label_mask(initial, font, px).0;
        for (mode, room, expected) in [
            ("auto", full_width, name),
            ("auto", full_width - 1, initial),
            ("auto", initial_width - 1, surname),
            ("full", 1, name),
            ("initial", 1, initial),
            ("surname", full_width, surname),
        ] {
            let text = display_name(name, mode, room, font);
            assert_eq!(
                (text.width, text.height, text.mask),
                pixel_sources::label_mask(expected, font, px),
                "{mode} {font} {room}"
            );
        }
    }
}

#[test]
fn selected_player_font_scrolls_exactly_to_the_last_column_inside_the_name_area() {
    let name = "Robin van der Meer";
    let mut scene = json!({
        "cards": [{"role": "player", "name": name, "number": "9", "label": "FW"}],
        "name_style": "full", "duration_ms": 2400
    });
    let legacy = frame(&*prepare(&scene, (64, 16)).unwrap(), 0);
    scene["player_font"] = "medium".into();
    let source = prepare(&scene, (64, 16)).unwrap();
    let (width, height, mask) = pixel_sources::label_mask(name, "medium", 7);
    assert!(width > 47 && height <= 9);
    let travel = width - 47;
    for (ms, offset) in [
        (0, 0),
        (350, 0),
        (1200, travel / 2),
        (2050, travel),
        (2399, travel),
    ] {
        let mut expected = legacy.clone();
        let top = 7 + (9 - height) / 2;
        for y in 7..16 {
            for x in 0..47 {
                let alpha = if (top..top + height).contains(&y) {
                    mask[((y - top) * width + x + offset) as usize]
                } else {
                    0
                };
                expected[(y * 64 + 17 + x) as usize] = [alpha, alpha, alpha, 255];
            }
        }
        assert_eq!(frame(&*source, ms), expected, "{ms}");
    }
}

#[test]
fn intro_preserves_original_card_timing_then_scrolls_the_incoming_icon_without_a_portrait() {
    let mut scene = settings();
    let mut intro = scene.clone();
    intro.as_object_mut().unwrap().remove("ticker");
    intro["duration_ms"] = 3600.into();
    scene["duration_ms"] = 13600.into();
    let old = prepare(&intro, (64, 16)).unwrap();
    let combined = prepare(&scene, (64, 16)).unwrap();
    assert_eq!(combined.duration_ms(), Some(13600));
    assert!(combined.animated() && combined.always_opaque());
    assert!(combined.retained_bytes() > old.retained_bytes());
    for ms in [0, 1799, 1800, 2800, 3599] {
        assert_eq!(frame(&*combined, ms), frame(&*old, ms));
    }
    assert!(frame(&*combined, 3599).contains(&PORTRAIT));
    assert!(frame(&*combined, 3600).iter().all(|&p| p == BLACK));
    scene["card_ms"] = 0.into();
    scene["duration_ms"] = 10000.into();
    let ticker = prepare(&scene, (64, 16)).unwrap();
    for ms in [0, 1000, 5000, 9999] {
        assert_eq!(frame(&*combined, 3600 + ms), frame(&*ticker, ms));
    }
    assert_eq!(
        combined.retained_bytes(),
        old.retained_bytes() + ticker.retained_bytes()
    );
    assert_eq!(frame(&*combined, u64::MAX), vec![BLACK; 1024]);
}

#[test]
fn banner_motion_uses_actual_panel_width_and_preserves_art_in_both_directions() {
    let mut scene = settings();
    scene["card_ms"] = 0.into();
    scene["duration_ms"] = 1001.into();
    scene["banner_hold_ms"] = 2750.into();
    scene["ticker_parts"] = json!([{"art": "badge"}, {"gap": 16}, {"art": "portrait"}]);
    scene["banner_motion"] = "overflow".into();
    assert_eq!(ticker_ms(&scene, 38), 2750);
    assert_eq!(ticker_ms_for_size(&scene, 12, (32, 32)), 6667);
    assert_eq!(ticker_ms_for_size(&scene, 100, (32, 32)), 1500);
    let wide = prepare(&scene, (64, 16)).unwrap();
    assert!(!wide.animated());
    let row = [
        vec![BLACK; 8],
        vec![BADGE; 16],
        vec![BLACK; 16],
        vec![PORTRAIT; 16],
        vec![BLACK; 8],
    ]
    .concat();
    assert_eq!(frame(&*wide, 0), row.repeat(16));
    assert_eq!(frame(&*wide, 1000), frame(&*wide, 0));
    let left = prepare(&scene, (32, 32)).unwrap();
    scene["banner_right"] = true.into();
    let right = prepare(&scene, (32, 32)).unwrap();
    assert!(left.animated() && right.animated());
    for step in 0_u64..=80 {
        let ms = (step * 1000).div_ceil(80);
        let pixel = frame(&*right, ms);
        assert_eq!(pixel, frame(&*left, ((80 - step) * 1000).div_ceil(80)));
        if step == 16 {
            assert!(pixel.contains(&PORTRAIT) && !pixel.contains(&BADGE));
        }
        if step == 0 || step == 80 {
            assert!(pixel.iter().all(|&p| p == BLACK));
        }
    }
    scene["banner_motion"] = "still".into();
    let still = prepare(&scene, (32, 32)).unwrap();
    assert!(!still.animated());
    assert_eq!(frame(&*still, 0), frame(&*still, 1000));
    assert_eq!(
        &frame(&*still, 0)[256..288],
        &[vec![BADGE; 16], vec![BLACK; 16]].concat()
    );
    scene["duration_ms"] = 8500.into();
    scene["card_ms"] = 3600.into();
    scene["skip_portrait_cards"] = true.into();
    let intro = prepare(&scene, (32, 32)).unwrap();
    assert!(intro.animated() && frame(&*intro, 3500).contains(&PORTRAIT));
    assert_eq!(frame(&*intro, 3600), frame(&*still, 0));
    scene["ticker_parts"] = json!([{"art": "portrait"}, {"gap": 16}, {"art": "badge"}]);
    let leading = prepare(&scene, (32, 32)).unwrap();
    assert!(!frame(&*leading, 3500).contains(&PORTRAIT));
    assert!(frame(&*leading, 3600).contains(&PORTRAIT));
}

#[test]
fn complete_pass_moves_every_column_left_in_order_on_all_panel_shapes() {
    let mut scene = settings();
    let (width, height, mask) = pixel_sources::tiny5(scene["ticker"].as_str().unwrap());
    scene["card_ms"] = 0.into();
    for (w, h, scale) in [(64, 16, 2), (32, 32, 2), (16, 64, 1)] {
        let travel = w + 34 + width * scale;
        scene["duration_ms"] = (travel * 25 + 1).into();
        let ticker = prepare(&scene, (w, h)).unwrap();
        assert!(ticker.animated() && ticker.always_opaque());
        let mut previous = frame(&*ticker, 0);
        assert!(previous.iter().all(|&p| p == BLACK));
        let text_height = (height * scale).min(h);
        let mut ink = 0;
        for step in 1..=travel {
            let current = frame(&*ticker, u64::from(step) * 25);
            for (y, (a, b)) in previous
                .chunks(w as usize)
                .zip(current.chunks(w as usize))
                .enumerate()
            {
                assert_eq!(&a[1..], &b[..w as usize - 1]);
                let incoming = b[w as usize - 1];
                let y = y as u32;
                let expected = if step <= 16 && ((h - 16) / 2..(h + 16) / 2).contains(&y) {
                    BADGE
                } else if (19..=32).contains(&step)
                    && y >= (h - 14) / 2
                    && (y - (h - 14) / 2) / 2 == (step - 19) / 2
                {
                    ICON
                } else if (35..=34 + width * scale).contains(&step)
                    && ((h - text_height) / 2..(h - text_height) / 2 + text_height).contains(&y)
                {
                    let row = (y - (h - text_height) / 2) * height / text_height;
                    let alpha = mask[(row * width + (step - 35) / scale) as usize];
                    ink += u32::from(alpha > 0);
                    [alpha, alpha, alpha, 255]
                } else {
                    BLACK
                };
                assert_eq!(incoming, expected, "{w}x{h} step {step}, row {y}");
            }
            previous = current;
        }
        assert!(ink > 0);
        assert!(previous.iter().all(|&p| p == BLACK));
    }
}

#[test]
fn measured_pass_includes_panel_and_icons_and_bounds_speed_and_duration() {
    let mut scene = settings();
    let (width, _, _) = pixel_sources::tiny5(scene["ticker"].as_str().unwrap());
    assert_eq!(
        ticker_ms(&scene, 38),
        (u64::from(64 + 34 + 2 * width) * 1000).div_ceil(38)
    );
    assert_eq!(ticker_ms(&scene, 0), ticker_ms(&scene, 12));
    assert_eq!(ticker_ms(&scene, u32::MAX), ticker_ms(&scene, 100));
    scene["ticker"] = "I".into();
    assert_eq!(ticker_ms(&scene, 100), 1500);
    scene["ticker"] = "É".repeat(280).into();
    assert_eq!(ticker_ms(&scene, 12), 45_000);
    scene["card_ms"] = 0.into();
    let source = prepare(&scene, (4096, 256)).unwrap();
    assert!(source.retained_bytes() < 64 * 1024);
    scene["ticker"] = "É".repeat(281).into();
    assert_eq!(ticker_ms(&scene, 38), 0);
    assert!(prepare(&scene, (64, 16)).is_err());
}

#[test]
fn damaged_assets_fall_back_to_shield_and_default_icon_and_invalid_timing_fails() {
    let mut scene = json!({
        "cards": [{"role": "yellow", "name": "X", "icon": [999]}],
        "ticker": "YC",
        "badge": "bad",
        "away": true,
        "away_color": [42, 43, 44]
    });
    let source = prepare(&scene, (64, 16)).unwrap();
    let p = frame(&*source, 1200);
    assert!(p.contains(&[42, 43, 44, 255]));
    assert!(p.contains(&[255, 230, 101, 255]));
    for size in [(1, 1), (2, 9), (28, 8)] {
        let source = prepare(&scene, size).unwrap();
        let mut p = vec![[0; 4]; (size.0 * size.1) as usize];
        for ms in [0, 500, 3000, u64::MAX] {
            source.paint(ms, &mut p);
            assert!(p.iter().all(|v| v[3] == 255));
        }
    }
    for invalid in [json!(-1), json!(3599), json!(3600), json!(u64::MAX)] {
        scene["card_ms"] = invalid;
        assert!(prepare(&scene, (64, 16)).is_err());
    }
    scene["ticker"] = " ".into();
    assert!(!prepare(&scene, (64, 16)).unwrap().animated());
}

fn inline(scene: &mut Value, width: u64) -> Box<dyn Source> {
    let ms = (64 + width) * 25;
    assert_eq!(ticker_ms(scene, 40), ms);
    scene["card_ms"] = 0.into();
    scene["duration_ms"] = (ms + 1).into();
    prepare(scene, (64, 16)).unwrap()
}

#[test]
fn banner_travel_uses_the_rendered_width_with_manual_and_auto_sizes_and_inline_art() {
    let mut scene = settings();
    let caption = " Ágy Pröpper ";
    scene["ticker_parts"] = json!([caption, {"gap": 3}, {"art": "badge"}]);
    for (font, size, px) in [
        ("hack", 0, 11),
        ("tiny", 0, 10),
        ("medium", 0, 14),
        ("arcade", 0, 12),
        ("tiny5", 8, 8),
        ("tiny", 64, 16),
        ("medium", 11, 11),
        ("arcade", 12, 12),
    ] {
        scene["banner_font"] = font.into();
        scene["banner_size"] = size.into();
        let (width, height, mask) = pixel_sources::label_mask(caption, font, px);
        let source = inline(&mut scene, u64::from(width + 19));
        let top = (16 - height.min(16)) / 2;
        let mut previous = frame(&*source, 0);
        for step in 1..=64 + width + 19 {
            let current = frame(&*source, u64::from(step) * 25);
            for (row, (a, b)) in previous.chunks(64).zip(current.chunks(64)).enumerate() {
                assert_eq!(&a[1..], &b[..63]);
                let y = row as u32;
                let expected = if (width + 4..=width + 19).contains(&step) {
                    BADGE
                } else if step <= width && (top..top + height.min(16)).contains(&y) {
                    let row = (y - top) * height / height.min(16);
                    let alpha = mask[(row * width + step - 1) as usize];
                    [alpha, alpha, alpha, 255]
                } else {
                    BLACK
                };
                assert_eq!(b[63], expected, "{font} step {step}, row {row}");
            }
            previous = current;
        }
        assert!(previous.iter().all(|&p| p == BLACK));
    }
}

#[test]
fn inline_gaps_preserve_full_travel_and_native_blank_tiles() {
    use pixel_core::TextTile;

    let mut scene = settings();
    for gap in 1..=80 {
        scene["ticker_parts"] = json!([{"art": "badge"}, {"gap": gap}, {"art": "portrait"}]);
        let rendered = inline(&mut scene, 32 + gap);
        assert_eq!(frame(&*rendered, (16 + gap) * 25)[63], BLACK);
        assert_eq!(frame(&*rendered, (17 + gap) * 25)[63], PORTRAIT);
    }

    let rendered = prepare(&scene, (64, 16)).unwrap();
    scene["panel_banner_speed"] = 40.into();
    let duration = ticker_ms(&scene, 40);
    assert_eq!(duration, (64 + 16 + 80 + 16) * 25 + 240);
    scene["duration_ms"] = duration.into();
    let panel = prepare(&scene, (64, 16)).unwrap();
    let tiles = &panel.native_text().unwrap().tiles;
    assert!(matches!(tiles[0], TextTile::Image(_)));
    assert!(
        tiles[1..11]
            .iter()
            .all(|tile| *tile == TextTile::Glyph([0; 16]))
    );
    assert!(matches!(tiles[11], TextTile::Image(_)));
    for step in 0..=176 {
        assert_eq!(frame(&*panel, step * 25), frame(&*rendered, step * 25));
    }
}

#[test]
fn inline_art_only_preserves_order_gap_width_and_substitution_roles() {
    let mut scene = settings();
    let home = [23, 45, 99, 255];
    let away = [17, 200, 21, 255];
    let outgoing = [88, 55, 22, 255];
    let sprite = |color| json!(encode(&RgbaImage::from_pixel(16, 16, Rgba(color))).unwrap());
    scene["home_badge"] = sprite(home);
    scene["away_badge"] = sprite(away);
    scene["cards"][0]["portrait"] = sprite(outgoing);
    scene["ticker_parts"] = json!([
        {"art": "home_badge"}, {"gap": 5}, {"art": "away_badge"}, {"art": "second_portrait"},
        {"art": "portrait"}, {"art": "badge"}, {"art": "icon"}
    ]);
    let source = inline(&mut scene, 5 * 16 + 5 + 14);
    for (offset, expected) in [
        (0, home),
        (21, away),
        (37, outgoing),
        (53, PORTRAIT),
        (69, BADGE),
    ] {
        let p = frame(&*source, (64 + offset) * 25);
        for row in p.chunks(64) {
            assert_eq!(row[..16], [expected; 16]);
            if offset == 0 {
                assert_eq!(row[16..21], [BLACK; 5]);
            }
        }
    }
    let end = frame(&*source, (64 + 85) * 25);
    assert_eq!(end.iter().filter(|&&c| c == ICON).count(), 28);
    assert!(end.iter().all(|&c| c == BLACK || c == ICON));
    scene["cards"].as_array_mut().unwrap().pop();
    scene["ticker_parts"] = json!([{"art": "portrait"}, {"art": "second_portrait"}]);
    let single = inline(&mut scene, 32);
    for row in frame(&*single, 64 * 25).chunks(64) {
        assert!(!row[..16].contains(&outgoing));
        assert_eq!(row[16..32], [outgoing; 16]);
    }
}

#[test]
fn inline_text_preserves_spaces_and_changes_only_the_glyph_tint() {
    let mut scene = settings();
    scene["ticker_color"] = json!([99, 205, 127]);
    scene["ticker_parts"] = json!(["  A ", {"art": "badge"}, " B "]);
    let first = pixel_sources::tiny5("  A ").0 as usize * 2;
    let last = pixel_sources::tiny5(" B ").0 as usize * 2;
    let source = inline(&mut scene, (first + 16 + last) as u64);
    let p = frame(&*source, 64 * 25);
    for row in p.chunks(64) {
        assert_eq!(row[first..first + 16], [BADGE; 16]);
    }
    let tint = [99, 205, 127, 255];
    assert!(p.chunks(64).any(|row| row[..first].contains(&tint)));
    let tail = frame(&*source, (64 + first as u64 + 16) * 25);
    assert!(tail.contains(&tint));
    assert!(tail.iter().all(|&c| c == BLACK || c == tint));
}

#[test]
fn inline_fallbacks_show_both_clubs_and_a_shirt_and_keep_a_cleared_icon_visible() {
    let mut scene = json!({
        "cards": [{"name": "Kok", "role": "info", "number": "4"}],
        "home_name": "FEY", "away_name": "AZ", "away": true, "team": "AZ",
        "home_color": [111, 33, 55], "away_color": [42, 65, 123], "away_badge": "broken",
        "ticker_parts": [{"art": "home_badge"}, {"art": "away_badge"}, {"art": "portrait"}]
    });
    let source = inline(&mut scene, 48);
    let p = frame(&*source, 64 * 25);
    let mut reference = vec![BLACK; 1024];
    Sprite::shield("FEY", [111, 33, 55]).draw(&mut reference, 64, 0, 0, 16);
    Sprite::shield("AZ", [42, 65, 123]).draw(&mut reference, 64, 16, 0, 16);
    Sprite::shirt("4", [42, 65, 123]).draw(&mut reference, 64, 32, 0, 16);
    assert_eq!(p, reference);
    scene["ticker_parts"] = json!([{"art": "icon"}]);
    let source = inline(&mut scene, 16);
    assert!(frame(&*source, 64 * 25).contains(&[42, 65, 123, 255]));
}

#[test]
fn custom_player_art_fills_only_missing_photos_and_keeps_native_tile_timing() {
    let mut scene = settings();
    scene["ticker_parts"] = json!([{"art": "portrait"}, {"art": "second_portrait"}]);
    scene["skip_portrait_cards"] = true.into();
    scene["banner_icons"] = json!({
        "player": {"role": "player_icon", "icon": [64, 0, 0, 0, 0, 0, 1]}
    });
    let ticker = Ticker::new(&scene, (64, 16)).unwrap().unwrap();
    assert_eq!(ticker.embedded, 2);
    let mut expected = vec![BLACK; 1024];
    for row in expected.chunks_mut(64) {
        row[..16].fill(PORTRAIT);
    }
    icon(
        &mut expected,
        64,
        (16, 0, 16, 16),
        [64, 0, 0, 0, 0, 0, 1],
        [175, 199, 220],
    );
    assert_eq!(frame(&*inline(&mut scene, 32), 1600), expected);
    let native = ticker.panel_banner(40).unwrap();
    assert_eq!(native.duration_ms, 2640);
    let mut pixels = vec![BLACK; 1024];
    native.paint(1600, &mut pixels);
    assert_eq!(pixels, expected);

    scene["cards"][1]["portrait"] = "broken".into();
    scene["banner_icons"]["player"] = json!({"role": "player_icon", "color": [41, 42, 43]});
    let ticker = Ticker::new(&scene, (32, 32)).unwrap().unwrap();
    assert_eq!(ticker.embedded, 0);
    expected.fill(BLACK);
    for x in [0, 16] {
        icon(
            &mut expected,
            32,
            (x, 8, 16, 16),
            symbol("player_icon", BLUE).0,
            [41, 42, 43],
        );
    }
    ticker.paint(&mut pixels, 32, 65);
    assert_eq!(pixels, expected);
}

#[test]
fn unconfigured_or_unusable_player_art_keeps_the_numbered_shirt() {
    let mut scene = settings();
    scene["cards"][0]["number"] = "19".into();
    scene["ticker_parts"] = json!([{"art": "second_portrait"}]);
    let mut expected = vec![BLACK; 1024];
    Sprite::shirt("19", team_color(&scene)).draw(&mut expected, 64, 0, 0, 16);
    for player in [
        json!({"role": "player_icon", "icon": null, "color": null}),
        json!({"role": "player_icon", "icon": [0, 0, 0, 0, 0, 0, 0]}),
        json!({"role": "player_icon", "icon": [99], "color": [0, 0, 256]}),
    ] {
        scene["banner_icons"] = json!({"player": player});
        assert_eq!(frame(&*inline(&mut scene, 16), 1600), expected);
    }
}

#[test]
fn inline_parts_reject_ambiguous_or_excessive_content_and_bound_storage() {
    let mut scene = settings();
    scene["card_ms"] = 0.into();
    for invalid in [
        json!({}),
        json!([]),
        json!([" ", {"gap": 3}]),
        json!([5]),
        json!([{"art": "unknown"}]),
        json!([{"gap": 3, "art": "icon"}]),
        json!([{"art": "badge", "other": null}]),
        json!(["A", {"gap": 0}]),
        json!(["A", {"gap": 81}]),
        json!(["A", {"gap": 1.5}]),
        json!(["A", {"gap": "1"}]),
        json!(["É".repeat(140), "Ö".repeat(141)]),
        Value::Array(vec![json!("A"); 65]),
    ] {
        scene["ticker_parts"] = invalid;
        assert_eq!(ticker_ms(&scene, 38), 0);
        assert!(prepare(&scene, (64, 16)).is_err());
    }
    scene["ticker_parts"] = json!(["É".repeat(140), {"gap": 64}, "Ö".repeat(140)]);
    assert!(prepare(&scene, (64, 16)).is_ok());
    scene["ticker_parts"] = Value::Array(vec![json!({"art": "badge"}); 64]);
    let worst = prepare(&scene, (4096, 256)).unwrap();
    assert!((64 * 1024..80 * 1024).contains(&worst.retained_bytes()));
}
