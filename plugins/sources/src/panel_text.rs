use crate::{
    PANEL_TEXT, field,
    pixel_fonts::{self, Face},
    text::{FONT, TINY5},
};
use anyhow::{Context, Result, bail, ensure};
use pixel_core::{Control, Descriptor, NativeText, Source, TextEffect, TextTile};
use serde_json::{Value, json};
use std::f64::consts::TAU;

pub(super) fn descriptor() -> Descriptor {
    Descriptor {
        id: PANEL_TEXT,
        title: "sources-panel-text",
        defaults: json!({
            "text": "Hello!",
            "font": "hack",
            "foreground": [233, 255, 247],
            "effect": "left",
            "speed": 80,
            "native": true
        }),
        fields: vec![
            field("native", "sources-use-panel", Control::Toggle),
            field("text", "sources-field-text", Control::Text),
            pixel_fonts::font_field(),
            field("foreground", "sources-foreground", Control::Color),
            field(
                "effect",
                "sources-panel-effect",
                Control::Choice(&[
                    ("left", "sources-panel-left"),
                    ("right", "sources-panel-right"),
                    ("right-reverse", "sources-panel-reverse"),
                    ("fixed", "sources-panel-fixed"),
                    ("blink", "sources-panel-blink"),
                    ("breathe", "sources-panel-breathe"),
                    ("snow", "sources-panel-snow"),
                    ("laser", "sources-panel-laser"),
                ]),
            ),
            field("speed", "sources-panel-speed", Control::Number(1, 100)),
        ],
        prepare,
    }
}

fn glyph(ch: char) -> Result<[u8; 16]> {
    raster_cell(ch, &FONT, &[13.0, 12.0, 11.0, 10.0], 12)
}

fn raster_cell(ch: char, font: &fontdue::Font, sizes: &[f32], baseline: i32) -> Result<[u8; 16]> {
    if ch == ' ' {
        return Ok([0; 16]);
    }
    ensure!(
        !ch.is_control() && font.has_glyph(ch),
        "Unsupported character {ch:?}"
    );
    for &px in sizes {
        let metrics = font.metrics(ch, px);
        if metrics.width > 8 || metrics.height > 16 || metrics.ymin.unsigned_abs() > 16 {
            continue;
        }
        let top = baseline - metrics.ymin - metrics.height as i32;
        if metrics.advance_width == 0.0
            || metrics.width > 8
            || top < 0
            || top + metrics.height as i32 > 16
        {
            continue;
        }
        let (_, coverage) = font.rasterize(ch, px);
        let mut rows = [0u8; 16];
        for (i, alpha) in coverage.into_iter().enumerate() {
            if alpha >= 96 {
                rows[top as usize + i / metrics.width] |= 1 << (i % metrics.width);
            }
        }
        let columns = rows.iter().fold(0u8, |mask, bits| mask | bits);
        if columns != 0 {
            let left = columns.trailing_zeros();
            let margin = (left + columns.leading_zeros()) / 2;
            return Ok(rows.map(|bits| (bits >> left) << margin));
        }
    }
    bail!("Cannot render {ch:?} in a native text cell")
}

pub(super) fn prepare(settings: &Value, size: (u32, u32)) -> Result<Box<dyn Source>> {
    pixel_core::validate_size(size)?;
    let text = settings["text"]
        .as_str()
        .context("Native text is required")?;
    let count = text.chars().take(256).count();
    ensure!(
        count <= 255 && !text.trim().is_empty(),
        "Native text needs 1–255 characters"
    );
    let effect = match settings["effect"].as_str() {
        Some("fixed") => TextEffect::Fixed,
        Some("left") => TextEffect::Left,
        Some("right" | "right-reverse") => TextEffect::Right,
        Some("blink") => TextEffect::Blink,
        Some("breathe") => TextEffect::Breathe,
        Some("snow") => TextEffect::Snow,
        Some("laser") => TextEffect::Laser,
        _ => bail!("Unknown native text effect"),
    };
    let speed = settings["speed"]
        .as_u64()
        .filter(|s| (1..=100).contains(s))
        .context("Native text speed must be 1–100")? as u8;
    let foreground =
        serde_json::from_value(settings["foreground"].clone()).context("Invalid text color")?;
    let face = Face::from_settings(settings);
    let system = settings["font"]
        .as_str()
        .and_then(|s| s.strip_prefix("system:"))
        .and_then(crate::system_fonts::load);
    let mut glyphs = Vec::with_capacity(count);
    for ch in text.chars() {
        glyphs.push(match face.and_then(|face| face.cell(ch)) {
            Some(cell) => cell,
            None if settings["font"] == "tiny5" => {
                let font = if TINY5.has_glyph(ch) { &*TINY5 } else { &*FONT };
                raster_cell(ch, font, &[8.0], 10)?
            }
            None => match &system {
                Some(font) => raster_cell(ch, font, &[13., 12., 11., 10., 9., 8.], 12)
                    .or_else(|_| glyph(ch))?,
                None => glyph(ch)?,
            },
        });
    }
    if settings["effect"] == "right-reverse" {
        glyphs.reverse();
    }
    let once = settings["single_pass"] == true && effect == TextEffect::Left;
    if once {
        // Firmware loops even a one-shot alert. Keep a blank tail beyond the ten-second alert window.
        let window = (10_000 * usize::from(speed)).div_ceil(144 * 80);
        let tail = 254usize
            .saturating_sub(count)
            .min((count * 2).max(48).max(window.saturating_sub(count) + 18));
        ensure!(tail >= 18, "No room for single-pass panel text");
        glyphs.resize(count + tail, [0; 16]);
    }
    let native = NativeText {
        tiles: glyphs.into_iter().map(TextTile::Glyph).collect(),
        foreground,
        effect,
        speed,
    };
    Ok(Box::new(PanelText {
        native,
        count,
        once,
        size,
        enabled: settings["native"].as_bool().unwrap_or(true),
    }))
}

struct PanelText {
    enabled: bool,
    count: usize,
    once: bool,
    native: NativeText,
    size: (u32, u32),
}

impl PanelText {
    fn cell_width(&self) -> u32 {
        let (w, h) = self.size;
        let columns = match self.native.effect {
            TextEffect::Left | TextEffect::Right => 1,
            _ => self.native.tiles.len() as u32,
        };
        let width = (h / 2).min(w / columns).max(1);
        if width < 8 { width } else { width / 8 * 8 }
    }

    fn text_width(&self) -> u32 {
        self.cell_width() * self.count as u32
    }

    fn origin(&self, elapsed: u64, period: u64) -> i32 {
        let w = self.size.0 as i32;
        let text = self.text_width() as i32;
        let travel = w + text;
        let distance = (elapsed * travel as u64 / period) as i32;
        let center = (w - text).div_euclid(2);
        match self.native.effect {
            TextEffect::Left if self.once => w - distance,
            TextEffect::Left => (center.max(0) + text - distance).rem_euclid(travel) - text,
            TextEffect::Right => (center.min(w - text) + text + distance) % travel - text,
            _ => center,
        }
    }
}

impl Source for PanelText {
    fn native_text(&self) -> Option<&NativeText> {
        self.enabled.then_some(&self.native)
    }

    fn retained_bytes(&self) -> usize {
        self.native.tiles.capacity() * size_of::<TextTile>()
    }

    fn animated(&self) -> bool {
        self.native.effect != TextEffect::Fixed
    }

    fn duration_ms(&self) -> Option<u64> {
        let at_default_speed = match self.native.effect {
            TextEffect::Fixed => return None,
            TextEffect::Left | TextEffect::Right => {
                // At speed 80 the recorded 64×16 panel traverses 112 columns in about two seconds.
                u64::from(self.size.0 + self.text_width()) * 144 / u64::from(self.cell_width())
            }
            TextEffect::Blink => 1000,
            TextEffect::Breathe | TextEffect::Laser => 2000,
            TextEffect::Snow => 3000,
        };
        Some((at_default_speed * 80).div_ceil(u64::from(self.native.speed)))
    }

    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        let period = self.duration_ms().unwrap_or(1);
        if self.once && ms >= period {
            return;
        }
        let elapsed = ms % period;
        let phase = elapsed as f64 / period as f64;
        let effect = self.native.effect;
        if effect == TextEffect::Blink && phase >= 0.5 {
            return;
        }
        let (w, h) = (self.size.0 as i32, self.size.1 as i32);
        let cell = self.cell_width() as i32;
        let left = self.origin(elapsed, period);
        let top = h / 2 - cell;
        let block = (cell / 8).max(1);
        let [r, g, b] = self.native.foreground;
        let alpha = if effect == TextEffect::Breathe {
            (143.0 + 112.0 * (TAU * phase).cos()).round() as u8
        } else {
            255
        };
        for (index, tile) in self.native.tiles[..self.count].iter().enumerate() {
            let TextTile::Glyph(glyph) = tile else {
                continue;
            };
            let start = left + index as i32 * cell;
            if start + cell <= 0 || start >= w {
                continue;
            }
            for (row, bits) in glyph.iter().copied().enumerate() {
                for col in 0..8 {
                    if bits & (1 << col) == 0 {
                        continue;
                    }
                    let x = start + col * cell / 8;
                    let mut y = top + row as i32 * cell / 8;
                    let mut pixel = [r, g, b, alpha];
                    if effect == TextEffect::Snow {
                        let delay =
                            ((index * 97 + row * 31 + col as usize * 53) % 101) as f64 / 400.0;
                        let fall = ((phase - delay) / 0.75).clamp(0.0, 1.0);
                        let offset = if fall < 0.5 { fall } else { fall - 1.0 };
                        y += (offset * 2.0 * f64::from(h)).round() as i32;
                    } else if effect == TextEffect::Laser {
                        let sweep = f64::from(self.text_width()) * phase;
                        let distance =
                            (sweep - f64::from(x - left)).rem_euclid(f64::from(self.text_width()));
                        pixel[3] =
                            (70.0 + 185.0 * (-distance / f64::from(cell)).exp()).round() as u8;
                    }
                    for dy in y.max(0)..(y + block).min(h) {
                        let base = dy * w;
                        let first = base + x.clamp(0, w);
                        let last = base + (x + block).clamp(0, w);
                        pixels[first as usize..last as usize].fill(pixel);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn plain_glyphs(text: &NativeText) -> Vec<[u8; 16]> {
    text.tiles
        .iter()
        .map(|t| match t {
            TextTile::Glyph(bits) => *bits,
            TextTile::Image(_) => panic!("unexpected image in plain text"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(source: &dyn Source, size: (u32, u32), ms: u64) -> Vec<[u8; 4]> {
        let mut pixels = vec![[0; 4]; (size.0 * size.1) as usize];
        source.paint(ms, &mut pixels);
        pixels
    }

    #[test]
    fn one_shot_panel_alert_has_wire_padding_but_no_second_pass_in_preview() {
        let size = (64, 16);
        let mut settings = descriptor().defaults;
        let looping = prepare(&settings, size).unwrap();
        settings["single_pass"] = true.into();
        let once = prepare(&settings, size).unwrap();
        let travel = once.duration_ms().unwrap();
        assert_eq!(Some(travel), looping.duration_ms());
        let glyphs = &plain_glyphs(once.native_text().unwrap());
        assert!(glyphs.len() * 144 > 10_000);
        assert!(glyphs[6..].iter().all(|cell| *cell == [0; 16]));
        assert!(frame(&*once, size, travel / 2).iter().any(|p| p[3] != 0));
        assert_eq!(frame(&*once, size, travel + travel / 2), vec![[0; 4]; 1024]);
        settings["text"] = "A".repeat(236).into();
        assert_eq!(
            prepare(&settings, size)
                .unwrap()
                .native_text()
                .unwrap()
                .tiles
                .len(),
            254
        );
        settings["text"] = "A".repeat(237).into();
        assert!(prepare(&settings, size).is_err());
    }

    #[test]
    fn tiny5_native_cells_share_an_eight_pixel_type_size_and_baseline() {
        let mut settings = descriptor().defaults;
        settings["font"] = json!("tiny5");
        settings["text"] = json!("Féga 01");
        let source = prepare(&settings, (64, 16)).unwrap();
        let cells = &plain_glyphs(source.native_text().unwrap());
        let bottom = |i: usize| cells[i].iter().rposition(|&bits| bits != 0).unwrap();
        assert_eq!(cells[0].iter().filter(|&&b| b != 0).count(), 5);
        assert_eq!(bottom(0), 9);
        assert_eq!(bottom(1), 9);
        assert!(bottom(2) > 9);
        assert_eq!(bottom(3), 9);
        assert_eq!(cells[4], [0; 16]);
        assert_ne!(cells[5], cells[6]);
        settings["text"] = json!("\u{10ffff}");
        assert!(prepare(&settings, (64, 16)).is_err());
    }

    #[test]
    fn fixed_preview_matches_native_cells_and_preserves_a_common_baseline() {
        let size = (64, 16);
        let settings = json!({
            "text": "F xgéA",
            "foreground": [10, 20, 30],
            "effect": "fixed",
            "speed": 1
        });
        let source = prepare(&settings, size).unwrap();
        let native = source.native_text().unwrap();
        assert_eq!(native.effect, TextEffect::Fixed);
        assert_eq!(native.foreground, [10, 20, 30]);
        assert_eq!(native.speed, 1);
        assert!(!source.animated());
        assert_eq!(source.duration_ms(), None);
        assert_eq!(native.tiles.len(), 6);
        let cells = &plain_glyphs(native);
        assert_eq!(cells[1], [0; 16]);
        for glyph in cells {
            let columns = glyph.iter().fold(0u8, |mask, bits| mask | bits);
            assert!(columns.leading_zeros().abs_diff(columns.trailing_zeros()) <= 1);
        }
        let bottom = |cell: &[u8; 16]| cell.iter().rposition(|&bits| bits != 0).unwrap();
        assert_eq!(bottom(&cells[0]), 11);
        assert_eq!(bottom(&cells[2]), 11);
        assert!(bottom(&cells[3]) > 11);
        assert_eq!(cells[0][11] & 0xf0, 0, "F stem must be on the left");
        let pixels = frame(&*source, size, u64::MAX);
        for (i, pixel) in pixels.iter().enumerate() {
            let x = i % 64;
            let y = i / 64;
            let ink = (8..56).contains(&x) && cells[x / 8 - 1][y] & (1 << (x % 8)) != 0;
            assert_eq!(*pixel, if ink { [10, 20, 30, 255] } else { [0; 4] });
        }
    }

    #[test]
    fn validates_character_count_and_rejects_unrepresentable_text_and_settings() {
        let mut settings = descriptor().defaults;
        let size = (64, 16);
        for ch in ' '..='~' {
            glyph(ch).unwrap();
        }
        settings["text"] = json!("é".repeat(255));
        let source = prepare(&settings, size).unwrap();
        assert_eq!(source.native_text().unwrap().tiles.len(), 255);
        assert_eq!(
            plain_glyphs(source.native_text().unwrap())
                .as_flattened()
                .len(),
            255 * 16
        );
        assert_eq!(source.retained_bytes(), 255 * size_of::<TextTile>());
        for invalid in ["", "  ", "x\ny", "A\tB", "x\u{10ffff}", &"a".repeat(256)] {
            settings["text"] = json!(invalid);
            assert!(prepare(&settings, size).is_err(), "{invalid:?}");
        }
        for (key, value) in [
            ("effect", json!("fade")),
            ("speed", json!(0)),
            ("speed", json!(101)),
            ("speed", json!(1.5)),
            ("foreground", json!([10, 20, 300])),
        ] {
            let mut settings = descriptor().defaults;
            settings[key] = value;
            assert!(prepare(&settings, size).is_err());
        }
        assert!(prepare(&descriptor().defaults, (0, 16)).is_err());
    }

    #[test]
    fn right_scroll_and_reverse_share_motion_but_have_opposite_reading_order() {
        let size = (64, 16);
        let mut settings = descriptor().defaults;
        settings["effect"] = json!("right-reverse");
        settings["text"] = json!("FAY123");
        let reverse = prepare(&settings, size).unwrap();
        let native = reverse.native_text().unwrap();
        assert_eq!(native.effect, TextEffect::Right);
        assert_eq!(plain_glyphs(native)[0], glyph('3').unwrap());
        assert_eq!(reverse.duration_ms(), Some(2016));
        settings["effect"] = json!("right");
        let forward = prepare(&settings, size).unwrap();
        assert_eq!(
            plain_glyphs(forward.native_text().unwrap())[0],
            glyph('F').unwrap()
        );
        settings["text"] = json!("321YAF");
        let equivalent = prepare(&settings, size).unwrap();
        for ms in [0, 18, 333, 920, 2016] {
            assert_eq!(frame(&*reverse, size, ms), frame(&*equivalent, size, ms));
        }
    }

    #[test]
    fn scrolling_moves_one_column_in_either_direction_and_wraps() {
        let mut settings = descriptor().defaults;
        let size = (64, 16);
        assert_eq!(settings["effect"], "left");
        assert_eq!(settings["speed"], 80);
        for (name, effect) in [("left", TextEffect::Left), ("right", TextEffect::Right)] {
            settings["effect"] = json!(name);
            let source = prepare(&settings, size).unwrap();
            let native = source.native_text().unwrap();
            assert_eq!(native.effect, effect);
            let period = source.duration_ms().unwrap();
            let mut previous = frame(&*source, size, 0);
            let mut blanks = 0;
            for ms in (18..=period).step_by(18) {
                let next = frame(&*source, size, ms);
                for (a, b) in previous
                    .as_chunks::<64>()
                    .0
                    .iter()
                    .zip(next.as_chunks::<64>().0)
                {
                    if effect == TextEffect::Left {
                        assert_eq!(a[1..], b[..63], "{name} {ms}");
                    } else {
                        assert_eq!(a[..63], b[1..], "{name} {ms}");
                    }
                }
                blanks += usize::from(next.iter().all(|pixel| pixel[3] == 0));
                previous = next;
            }
            assert!(blanks > 0);
            assert_eq!(previous, frame(&*source, size, 0));
        }
    }

    #[test]
    fn animated_effects_loop_and_follow_speed_on_varied_canvases() {
        for (name, effect) in [
            ("left", TextEffect::Left),
            ("right", TextEffect::Right),
            ("blink", TextEffect::Blink),
            ("breathe", TextEffect::Breathe),
            ("snow", TextEffect::Snow),
            ("laser", TextEffect::Laser),
        ] {
            for size in [(64, 16), (32, 32), (16, 64), (29, 11), (1, 1)] {
                let mut settings = descriptor().defaults;
                settings["effect"] = json!(name);
                let source = prepare(&settings, size).unwrap();
                assert_eq!(source.native_text().unwrap().effect, effect);
                assert!(source.animated());
                let period = source.duration_ms().unwrap();
                let start = frame(&*source, size, 0);
                let half = frame(&*source, size, period / 2);
                assert_eq!(start, frame(&*source, size, period));
                assert_eq!(
                    frame(&*source, size, u64::MAX),
                    frame(&*source, size, u64::MAX % period)
                );
                if size.0 > 1 {
                    assert!(start.iter().any(|pixel| pixel[3] > 0));
                    assert_ne!(start, half, "{name} {size:?}");
                }
                if effect == TextEffect::Blink {
                    assert!(half.iter().all(|pixel| pixel[3] == 0));
                }
                settings["speed"] = json!(100);
                assert!(prepare(&settings, size).unwrap().duration_ms().unwrap() < period);
            }
        }
    }
}
