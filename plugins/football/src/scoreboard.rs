use crate::graphics::{Pixel, Rect, Rgb, Text, digits};
use image::{GrayImage, imageops};
use pixel_sources::CLOCK_FONTS;
use serde_json::Value;

pub(super) fn phase(
    pixels: &mut [Pixel],
    stride: u32,
    area: Rect,
    phase: &str,
    time: &str,
    tint: Rgb,
) -> Rect {
    let (x, y, w, h) = area;
    let scale = (h / 5).min(w / (8 + time.len() as u32 * 4));
    if scale == 0 {
        return area;
    }
    let width = 7 * scale;
    Text::styled(phase, "tiny", 5).draw(pixels, stride, (x, y, width, h), tint, 0);
    let inset = width + scale;
    (x + inset, y, w - inset, h)
}

pub(super) struct Face {
    font: &'static str,
    size: u32,
}

impl Face {
    pub fn new(font: &Value, size: &Value) -> Self {
        let font = CLOCK_FONTS
            .iter()
            .find(|(name, _)| font == *name)
            .map_or("classic", |&(name, _)| name);
        Self {
            font,
            size: size.as_u64().unwrap_or(0).min(64) as u32,
        }
    }

    pub fn is_classic(&self) -> bool {
        self.font == "classic"
    }

    pub fn draw(&self, pixels: &mut [Pixel], stride: u32, area: Rect, value: &str, tint: Rgb) {
        let (x, y, w, h) = area;
        if value.is_empty() || w == 0 || h == 0 {
            return;
        }
        let height = if self.size == 0 { h } else { h.min(self.size) };
        if self.is_classic() {
            digits(
                pixels,
                stride,
                (x, y + (h - height) / 2, w, height),
                value,
                tint,
            );
            return;
        }
        let mut line = self.fit(value, w, height);
        // Thin strokes can be entirely subpixel on a six-row clock.
        if let Some(peak @ 1..=254) = line.mask.iter().copied().max() {
            for alpha in &mut line.mask {
                *alpha = (u16::from(*alpha) * 255 / u16::from(peak)) as u8;
            }
        }
        let left = x + (w - line.width) / 2;
        let top = y + (h - line.height) / 2;
        line.draw(
            pixels,
            stride,
            (left, top, line.width, line.height),
            tint,
            0,
        );
    }

    fn fit(&self, value: &str, w: u32, h: u32) -> Text {
        let grid = match self.font {
            "tiny5" => 8,
            "tiny" => 5,
            "medium" => 7,
            "arcade" => 12,
            _ => 1,
        };
        let mut high = if self.size == 0 {
            (h * 2).min(64)
        } else {
            self.size
        };
        let mut low = 4;
        let mut best = None;
        while low <= high {
            let px = (high + low) / 2;
            let line = Text::styled(value, self.font, px);
            if line.width <= w && line.height <= h {
                best = Some((px, line));
                low = px + 1;
            } else {
                high = px - 1;
            }
        }
        if let Some((px, line)) = best {
            if self.size == 0 && px >= grid && !px.is_multiple_of(grid) {
                let aligned = Text::styled(value, self.font, px / grid * grid);
                if aligned.width <= w && aligned.height <= h {
                    return aligned;
                }
            }
            return line;
        }

        let line = Text::styled(value, self.font, 4);
        let width = w.min(line.width);
        let height = h.min(line.height);
        let image = GrayImage::from_raw(line.width, line.height, line.mask).unwrap();
        let mask =
            imageops::resize(&image, width, height, imageops::FilterType::Triangle).into_raw();
        Text {
            width,
            height,
            mask,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{graphics::BLACK, prepare};
    use serde_json::json;

    fn render(settings: &Value, size: (u32, u32)) -> Vec<Pixel> {
        let mut pixels = vec![BLACK; (size.0 * size.1) as usize];
        prepare(settings, size).unwrap().paint(0, &mut pixels);
        pixels
    }

    #[test]
    fn whistle_keeps_the_phase_and_extra_minutes_in_separate_clock_columns() {
        for &(font, _) in CLOCK_FONTS {
            for (phase, period, whistle) in [
                ("HT", 1, "45+2'"),
                ("FT", 2, "90+7'"),
                ("HT", 3, "105'"),
                ("FT", 4, "120+12'"),
            ] {
                let mut settings = json!({
                    "clock": phase, "period": period, "whistle": whistle,
                    "clock_font": font, "clock_color": [255, 0, 0], "extra_color": [0, 255, 0]
                });
                for (w, h) in [(64, 16), (32, 32)] {
                    let pixels = render(&settings, (w, h));
                    let left = (w as usize - 32) / 2;
                    let rows = pixels.chunks_exact(w as usize).skip(h as usize - 6);
                    let area: Vec<_> = rows.map(|row| &row[left..left + 32]).collect();
                    assert!(area.iter().any(|row| row[..7].contains(&[255, 0, 0, 255])));
                    assert!(area.iter().all(|row| row[7] == BLACK));
                    assert!(
                        area.iter().any(|row| row[8..].contains(&[0, 255, 0, 255])),
                        "{font}"
                    );
                }
                let narrow = render(&settings, (16, 64));
                settings["clock"] = json!(whistle);
                assert_eq!(narrow, render(&settings, (16, 64)));
                settings["clock"] = json!("13'");
                let changed = render(&settings, (64, 16));
                settings["whistle"] = Value::Null;
                assert_eq!(changed, render(&settings, (64, 16)));
            }
        }
    }

    #[test]
    fn classic_added_time_uses_solid_red_only_in_the_clock_rows() {
        let red = [255, 55, 50, 255];
        let regular = render(&json!({"clock": "21'", "period": 2}), (64, 16));
        assert!(!regular.contains(&red));
        for (clock, period) in [("90+3'", 2), ("102'", 3), ("115'", 4)] {
            let added = render(&json!({"clock": clock, "period": period}), (64, 16));
            let mut found = false;
            for (row, pixels) in added.as_chunks::<64>().0.iter().enumerate() {
                if row >= 10 {
                    let clock = &pixels[16..48];
                    found |= clock.contains(&red);
                    assert!(clock.iter().all(|&pixel| pixel == BLACK || pixel == red));
                } else {
                    assert_eq!(pixels, &regular[row * 64..(row + 1) * 64]);
                }
            }
            assert!(found, "{clock}");
        }
    }

    #[test]
    fn configured_added_time_color_keeps_the_full_height_score_above_it() {
        let settings = json!({"clock": "90+3'", "period": 2, "extra_color": [255, 51, 170]});
        let pixels = render(&settings, (64, 16));
        let center = pixels.as_chunks::<64>().0.iter().map(|row| &row[16..48]);
        assert!(
            center
                .clone()
                .take(10)
                .skip(7)
                .any(|row| row.contains(&[255; 4]))
        );
        assert!(
            center
                .skip(10)
                .any(|row| row.contains(&[255, 51, 170, 255]))
        );
    }

    #[test]
    fn legacy_and_explicit_classic_keep_the_original_digits() {
        let original = render(&json!({}), (64, 16));
        let mut expected = vec![BLACK; 64 * 16];
        digits(&mut expected, 64, (16, 0, 32, 10), "2-1", [255; 3]);
        digits(&mut expected, 64, (16, 10, 32, 6), "74", [245, 242, 187]);
        for row in 0..16 {
            let center = 64 * row + 16..64 * row + 48;
            assert_eq!(original[center.clone()], expected[center]);
        }
        for font in ["classic", "unknown"] {
            let settings = json!({
                "score_font": font,
                "score_size": 0,
                "clock_font": font,
                "clock_size": 0
            });
            assert_eq!(render(&settings, (64, 16)), original);
        }
    }

    #[test]
    fn independent_font_and_size_changes_stay_in_their_rows() {
        let original = render(&json!({}), (64, 16));
        for (key, value, rows) in [
            ("score_font", json!("medium"), 0..10),
            ("score_size", json!(5), 0..10),
            ("clock_font", json!("arcade"), 10..16),
            ("clock_size", json!(3), 10..16),
        ] {
            let next = render(&json!({(key): value}), (64, 16));
            assert_ne!(original, next, "{key}");
            for (i, (a, b)) in original.iter().zip(next).enumerate() {
                if !rows.contains(&(i / 64)) || !(16..48).contains(&(i % 64)) {
                    assert_eq!(*a, b, "{key} at {i}");
                }
            }
        }
    }

    #[test]
    fn custom_sizes_are_centered_and_never_grow_to_fill_the_row() {
        let settings = json!({"score_font": "tiny", "score_size": 5, "clock": ""});
        let pixels = render(&settings, (64, 16));
        let mut expected = vec![BLACK; 64 * 16];
        Text::styled("2-1", "tiny", 5).draw(&mut expected, 64, (26, 5, 11, 5), [255; 3], 0);
        for row in 0..16 {
            let center = 64 * row + 16..64 * row + 48;
            assert_eq!(pixels[center.clone()], expected[center]);
        }
    }

    #[test]
    fn custom_faces_keep_extra_time_tinted_and_both_labels_visible_on_narrow_panels() {
        for &(font, _) in &CLOCK_FONTS[1..] {
            let settings = json!({
                "score_font": font, "score_color": [255, 0, 0], "home_score": 99, "away_score": 88,
                "clock_font": font, "clock_size": 64, "clock": "120+12′", "extra_color": [0, 255, 0],
                "clock_color": [0, 0, 255]
            });
            for (size, (left, top, width, split, end)) in [
                ((64, 16), (16, 0, 32, 10, 16)),
                ((16, 64), (0, 16, 16, 36, 48)),
                ((32, 32), (0, 16, 32, 26, 32)),
                ((8, 32), (0, 8, 8, 18, 24)),
            ] {
                let pixels = render(&settings, size);
                for (rows, channel) in [(top..split, 0), (split..end, 1)] {
                    let mut visible = false;
                    for y in rows {
                        for x in left..left + width {
                            let mut pixel = pixels[(y * size.0 + x) as usize];
                            visible |= pixel[channel] > 0;
                            pixel[channel] = 0;
                            assert_eq!(pixel, BLACK);
                        }
                    }
                    assert!(visible, "{font} {size:?} channel {channel}");
                }
            }
        }
    }
}
