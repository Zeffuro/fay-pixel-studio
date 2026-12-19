use super::*;
use crate::text::Text;
use pixel_core::Source;
use serde_json::json;

fn paint(text: &Text, ms: u64) -> Vec<[u8; 4]> {
    let mut pixels = vec![[0; 4]; (text.size.0 * text.size.1) as usize];
    text.paint(ms, &mut pixels);
    pixels
}

fn frame(ms: u64, pixel: [u8; 4]) -> Value {
    json!([ms, STANDARD.encode(pixel.repeat(256))])
}

#[test]
fn colored_runs_keep_the_same_glyph_coverage_and_motion_as_plain_text() {
    for font in ["hack", "tiny5", "tiny", "medium", "arcade"] {
        for (size, spacing, mono) in [
            (0, 0, false),
            (11, 0, false),
            (19, -2, true),
            (15, 2, false),
        ] {
            let mut cfg = json!({
                "text": "jÁ gÇ",
                "font": font,
                "size": size,
                "letter_spacing": spacing,
                "monospace": mono,
                "ticker": true,
                "speed": 100,
                "color": [0, 0, 255],
                "shadow": true,
                "outline": 1,
                "shadow_size": 1,
                "opacity": 70
            });
            let plain = Text::new(&cfg, (96, 32));
            cfg["_runs"] = json!([{"text": "  jÁ "}, {"text": "  gÇ  ", "color": [255, 0, 0]}]);
            let rich = Text::new(&cfg, (96, 32));
            assert!(rich.inline.is_some());
            assert_eq!(rich.strip.mask, plain.strip.mask);
            assert_eq!(rich.duration_ms(), plain.duration_ms());
            let ms = plain.travel() * 5;
            let reference = paint(&plain, ms);
            let painted = paint(&rich, ms);
            for (p, q) in reference.iter().zip(&painted) {
                assert_eq!(p[3], q[3]);
            }
            assert!(painted.iter().any(|p| p[2] > 100 && p[0] == 0));
            assert!(painted.iter().any(|p| p[0] > 100 && p[2] == 0));
        }
    }
}

#[test]
fn repeated_icons_share_timed_rgba_frames_and_leave_text_fixed() {
    let red = [255, 0, 0, 128];
    let green = [0, 255, 0, 255];
    for font in ["hack", "medium", "tiny5"] {
        let settings = json!({
            "font": font, "input": "literal", "letter_spacing": 2, "color": [0, 0, 255],
            "_runs": [{"icon": 0}, {"text": "gÁ"}, {"icon": 0}],
            "_icons": [[frame(30, red), frame(70, green)]]
        });
        let text = Text::new(&settings, (80, 16));
        assert!(text.animated());
        assert_eq!(text.strip.height, 16);
        assert_eq!(text.inline.as_ref().unwrap().icons.len(), 1);
        assert!(text.retained_bytes() >= 2048);
        let left = (80 - text.strip.width as usize) / 2;
        let right = left + text.strip.width as usize - 16;
        for ms in [0, 29, 30, 99, 100, u64::MAX] {
            let pixels = paint(&text, ms);
            let expected = if ms % 100 < 30 { red } else { green };
            for row in pixels.as_chunks::<80>().0 {
                assert_eq!(&row[left..left + 16], &[expected; 16]);
                assert_eq!(&row[right..right + 16], &[expected; 16]);
            }
            assert!(pixels.iter().any(|p| p[2] == 255 && p[3] > 0));
        }
    }
}

#[test]
fn icons_scroll_with_their_own_alpha_outline_and_shadow_faded_once() {
    let mut rgba = [0u8; 1024];
    rgba[..4].copy_from_slice(&[200, 0, 0, 255]);
    let cfg = json!({
        "_runs": [{"icon": 0}], "_icons": [[[10, STANDARD.encode(rgba)]]],
        "outline": 1, "outline_color": [0, 200, 0], "opacity": 50,
        "shadow": true, "shadow_color": [0, 0, 200], "shadow_x": 2, "shadow_y": 2
    });
    let fixed = Text::new(&cfg, (20, 20));
    assert!(!fixed.animated());
    let pixels = paint(&fixed, 0);
    assert_eq!(pixels[0], [0, 200, 0, 128]);
    assert_eq!(pixels[21], [200, 0, 0, 128]);
    assert_eq!(pixels[63], [0, 0, 200, 128]);
    assert_eq!(pixels[399], [0; 4]);
    let mut moving = cfg;
    moving["ticker"] = true.into();
    moving["speed"] = 100.into();
    let moving = Text::new(&moving, (20, 20));
    assert_eq!(moving.duration_ms(), Some(640));
    assert!(paint(&moving, 0).iter().all(|p| *p == [0; 4]));
    assert_eq!(paint(&moving, 200), pixels);
    assert!(paint(&moving, 400).iter().all(|p| *p == [0; 4]));
}

#[test]
fn continuous_chat_tiles_colored_text_and_animated_emotes_on_the_same_clock() {
    let red = [255, 0, 0, 255];
    let green = [0, 255, 0, 255];
    let text = Text::new(
        &json!({
            "_runs": [{"icon": 0}, {"text": "F", "color": [0, 0, 255]}],
            "_icons": [[frame(30, red), frame(70, green)]],
            "font": "tiny",
            "ticker": true,
            "repeat": true,
            "repeat_mode": "continuous",
            "gap": 3,
            "speed": 100
        }),
        (64, 16),
    );
    let period = text.style.width as usize + 3;
    for (ms, color) in [(0, red), (30, green), (100, red)] {
        let pixels = paint(&text, ms);
        for row in pixels.as_chunks::<64>().0 {
            assert_eq!(&row[..64 - period], &row[period..]);
        }
        assert!(pixels.contains(&color));
        assert!(pixels.contains(&[0, 0, 255, 255]));
    }
}

#[test]
fn explicit_space_counts_survive_layout_with_bitmap_and_outline_fonts() {
    for font in ["tiny", "medium", "arcade", "hack", "tiny5"] {
        let line = |gap| {
            Text::new(
                &json!({
                    "font": font,
                    "size": 12,
                    "letter_spacing": 1,
                    "_runs": [{"text": "A"}, {"spaces": gap}, {"text": "B"}]
                }),
                (256, 16),
            )
        };
        let single = line(1);
        let five = line(5);
        let ten = line(10);
        assert!(single.inline.is_some() && five.inline.is_some() && ten.inline.is_some());
        assert!(
            five.strip.width > single.strip.width && ten.strip.width > five.strip.width,
            "{font}"
        );
        assert!(line(80).inline.is_some());
        assert!(line(81).inline.is_none());
    }
}

#[test]
fn sparse_symbols_survive_tiny_fonts_alongside_smaller_chat_emotes() {
    for size in 1..=6 {
        let settings = json!({
            "size": size,
            "_runs": [{"symbol": [0, 0, 0, 8, 0, 0, 0], "color": [215, 89, 61]}, {"icon": 0}],
            "_icons": [[frame(30, [61, 89, 215, 255])]]
        });
        let text = Text::new(&settings, (64, 16));
        let pixels = paint(&text, 0);
        assert_eq!(
            pixels.iter().filter(|&&p| p == [215, 89, 61, 255]).count(),
            4
        );
        assert_eq!(
            pixels.iter().filter(|&&p| p == [61, 89, 215, 255]).count(),
            size * size
        );
        assert_eq!(text.strip.width, 16 + size as i32);
    }
}

#[test]
fn symbols_keep_their_own_budget_and_share_duplicates_with_animated_emotes_present() {
    let settings = json!({
        "_runs": [
            {"symbol": [127, 64, 64, 64, 64, 64, 64], "color": [215, 89, 61]},
            {"icon": 15},
            {"spaces": 1},
            {"symbol": [127, 64, 64, 64, 64, 64, 64], "color": [215, 89, 61]}
        ],
        "_icons": vec![vec![frame(30, [25, 75, 205, 255]), frame(30, [80, 170, 215, 255])];16]
    });
    let text = Text::new(&settings, (96, 16));
    assert_eq!(text.inline.as_ref().unwrap().icons.len(), 17);
    for (ms, rgb) in [(0, [25, 75, 205, 255]), (35, [80, 170, 215, 255])] {
        let pixels = paint(&text, ms);
        assert_eq!(
            pixels.iter().filter(|&&p| p == [215, 89, 61, 255]).count(),
            2 * 13 * 4
        );
        assert_eq!(pixels.iter().filter(|&&p| p == rgb).count(), 16 * 16);
    }
}

#[test]
fn invalid_inline_data_and_nonliteral_inputs_use_the_existing_text() {
    let icon = frame(40, [255; 4]);
    let plain = Text::new(&json!({"text": "Fallback"}), (64, 16));
    for icons in [
        json!([]),
        json!([[["40", "bad"]]]),
        json!([[[10, "!".repeat(1368)]]]),
        json!([[[10, STANDARD.encode([1; 1025])]]]),
        json!([[frame(0, [0; 4])]]),
        json!([[frame(u64::MAX, [0; 4]), icon]]),
        json!([vec![&icon; 121]]),
        json!(vec![vec![&icon]; 17]),
        json!(vec![vec![&icon; 97]; 5]),
    ] {
        let cfg = json!({"text": "Fallback", "_runs": [{"icon": 0}], "_icons": icons});
        let text = Text::new(&cfg, (64, 16));
        assert!(text.inline.is_none());
        assert_eq!(paint(&text, 0), paint(&plain, 0));
    }
    for input in ["template", "file"] {
        let cfg = json!({"text": "Fallback", "input": input, "_runs": [{"text": "ignored"}]});
        assert_eq!(paint(&Text::new(&cfg, (64, 16)), 0), paint(&plain, 0));
    }
}

#[test]
fn icons_and_letters_share_the_line_limit() {
    let cfg = json!({
        "font": "tiny", "size": 5, "letter_spacing": -8,
        "_runs": [{"icon": 0}, {"text": "A".repeat(500)}, {"icon": 0}],
        "_icons": [[frame(50, [255;4])]]
    });
    let text = Text::new(&cfg, (32, 16));
    let inline = text.inline.as_ref().unwrap();
    assert_eq!(inline.items.len(), 300);
    assert_eq!(inline.frames(0).count(), 1);
    assert_eq!(inline.edge, 5);
    assert_eq!(text.strip.width, 302);
}

#[test]
fn each_icon_uses_its_own_frame_clock_and_auto_size_fits_short_panels() {
    let a = [255, 0, 0, 255];
    let b = [0, 255, 0, 255];
    let cfg = json!({
        "_runs": [{"icon": 0}, {"icon": 1}],
        "_icons": [[frame(20, a), frame(30, b)], [frame(30, b), frame(40, a)]]
    });
    let text = Text::new(&cfg, (16, 8));
    for (ms, left, right) in [(0, a, b), (20, b, b), (30, b, a), (50, a, a), (70, b, b)] {
        let pixels = paint(&text, ms);
        for row in pixels.as_chunks::<16>().0 {
            assert_eq!(row[..8], [left; 8]);
            assert_eq!(row[8..], [right; 8]);
        }
    }
}
