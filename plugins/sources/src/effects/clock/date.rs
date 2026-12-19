use super::{Pixel, formatted::ClockFont};
use crate::{color, draw_label, text::clock_pattern};
use anyhow::Result;
use chrono::{DateTime, Datelike, FixedOffset, Local, NaiveDate};
use pixel_core::Source;
use serde_json::Value;
use std::sync::Mutex;

pub(crate) fn prepare(settings: &Value, size: (u32, u32)) -> Result<Box<dyn Source>> {
    pixel_core::validate_size(size)?;
    Ok(Box::new(Calendar::new(settings, size)))
}

struct Calendar {
    size: (u32, u32),
    font: ClockFont,
    color: [u8; 3],
    accent: [u8; 3],
    language: &'static str,
    transparent: bool,
    cache: Mutex<Frame>,
}

struct Frame {
    date: Option<NaiveDate>,
    pixels: Vec<Pixel>,
}

impl Calendar {
    fn new(settings: &Value, size: (u32, u32)) -> Self {
        Self {
            size,
            font: ClockFont::new(settings),
            color: color(&settings["color"], [211, 255, 242]),
            accent: color(&settings["accent"], [255, 99, 125]),
            language: crate::text::calendar::selected(settings),
            transparent: settings["transparent"] == true,
            cache: Mutex::new(Frame {
                date: None,
                pixels: vec![[0; 4]; (size.0 * size.1) as usize],
            }),
        }
    }

    fn paint_at(&self, now: DateTime<FixedOffset>, pixels: &mut [Pixel]) {
        let date = now.date_naive();
        let mut frame = self.cache.lock().unwrap();
        if frame.date != Some(date) {
            self.render(now, &mut frame.pixels);
            frame.date = Some(date);
        }
        pixels.copy_from_slice(&frame.pixels);
    }

    fn render(&self, now: DateTime<FixedOffset>, pixels: &mut [Pixel]) {
        let (w, h) = self.size;
        pixels.fill(if self.transparent {
            [0; 4]
        } else {
            [0, 0, 0, 255]
        });
        let day = now.day().to_string();
        let year = now.year().to_string();
        let month = clock_pattern(now, "%b", self.language).to_uppercase();
        if w >= 36 && h >= 12 {
            let badge = h.min((w / 4).clamp(12, 24));
            let line = h / 2;
            let available = w - badge - 3;
            let first = self
                .font
                .fit(&format!("{month} {year}"), (available, line), false);
            let mut weekday = clock_pattern(now, "%A", self.language);
            if let Some(first) = weekday.chars().next() {
                weekday.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
            }
            let second = self.font.fit(&weekday, (available, line), false);
            let width = available.min(first.width.max(second.width) as u32);
            let left = (available - width) / 2;
            self.icon(pixels, &day, left, (h - badge) / 2, badge);
            let x = left + badge + 3;
            first.center(pixels, w, (x, 0, width, line), self.accent);
            second.center(pixels, w, (x, line, width, line), self.color);
        } else if h >= 24 && w >= 10 {
            let badge = w.min((h / 3).clamp(10, 20));
            self.icon(pixels, &day, (w - badge) / 2, 1, badge);
            let line = (h - badge - 1) / 3;
            let short = if self.language == "nl" {
                clock_pattern(now, "%A", "nl").chars().take(3).collect()
            } else {
                clock_pattern(now, "%a", self.language)
            };
            let rows = [month, year, short.to_uppercase()];
            for (i, label) in rows.iter().enumerate() {
                let top = badge + 1 + i as u32 * line;
                let text = self.font.fit(label, (w, line), false);
                text.center(pixels, w, (0, top, w, line), self.color);
            }
        } else {
            let text = self.font.fit(&format!("{day} {month}"), (w, h), false);
            text.center(pixels, w, (0, 0, w, h), self.color);
        }
    }

    fn icon(&self, pixels: &mut [Pixel], day: &str, left: u32, top: u32, edge: u32) {
        let radius = edge / 6;
        let [r, g, b] = self.accent;
        for y in 0..edge {
            for x in 0..edge {
                let dx = radius.saturating_sub(x.min(edge - 1 - x));
                let dy = radius.saturating_sub(y.saturating_sub(2).min(edge - 1 - y));
                let pixel = if y <= 3 && (x == edge / 4 || x == edge * 3 / 4) {
                    [255, 203, 211, 255]
                } else if (3..=edge / 3 + 1).contains(&y) {
                    [r, g, b, 255]
                } else if y >= 2 && dx * dx + dy * dy <= radius * (radius + 1) {
                    [237, 236, 244, 255]
                } else {
                    continue;
                };
                pixels[((top + y) * self.size.0 + left + x) as usize] = pixel;
            }
        }
        let area = (left, top + edge / 3 + 2, edge, 5);
        draw_label(pixels, self.size.0, area, day, [27, 36, 50]);
    }
}

impl Source for Calendar {
    fn paint(&self, _: u64, pixels: &mut [Pixel]) {
        self.paint_at(Local::now().fixed_offset(), pixels);
    }

    fn requires_live_input(&self) -> bool {
        true
    }

    fn always_opaque(&self) -> bool {
        !self.transparent
    }

    fn retained_bytes(&self) -> usize {
        self.font.retained_bytes()
            + self.cache.lock().unwrap().pixels.capacity() * size_of::<Pixel>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Strip;
    use serde_json::json;

    fn frame(calendar: &Calendar, time: &str) -> Vec<Pixel> {
        let mut pixels = vec![[42; 4]; (calendar.size.0 * calendar.size.1) as usize];
        calendar.paint_at(DateTime::parse_from_rfc3339(time).unwrap(), &mut pixels);
        assert!(pixels.iter().all(|p| p[3] == 255));
        pixels
    }

    #[test]
    fn live_date_follows_local_midnight_and_repaints_on_clock_rollback() -> Result<()> {
        let mut registry = pixel_core::Registry::default();
        crate::register(&mut registry)?;
        assert!(registry.is_live("date") && !registry.is_live("lamp"));
        let defaults = &registry.get("date").unwrap().defaults;
        assert!(
            !registry
                .prepare("date", defaults, (64, 16))?
                .always_opaque()
        );
        let mut opaque = defaults.clone();
        opaque["transparent"] = json!(false);
        let settings = &opaque;
        assert!(prepare(settings, (0, 16)).is_err());
        let source = registry.prepare("date", settings, (64, 16))?;
        assert!(source.requires_live_input() && source.animated() && source.always_opaque());
        assert!(source.retained_bytes() >= 4096 && source.duration_ms().is_none());
        let calendar = Calendar::new(settings, (64, 16));
        let before = frame(&calendar, "2026-12-31T23:59:59+01:00");
        assert!(before.contains(&[255, 99, 125, 255]));
        assert!(before.contains(&[211, 255, 242, 255]));
        assert!(before.contains(&[27, 36, 50, 255]));
        let after = frame(&calendar, "2027-01-01T00:00:00+01:00");
        assert_ne!(before, after);
        assert_eq!(after, frame(&calendar, "2027-01-01T23:59:59+01:00"));
        assert_eq!(before, frame(&calendar, "2026-12-31T23:00:00+00:00"));
        Ok(())
    }

    #[test]
    fn calendar_year_changes_even_when_day_month_and_weekday_match() {
        let calendar = Calendar::new(&json!({"language": "nl", "font": "tiny"}), (64, 16));
        let first = frame(&calendar, "2026-12-17T00:00:00Z");
        let next = frame(&calendar, "2037-12-17T00:00:00Z");
        assert!(first.contains(&[255, 99, 125, 255]));
        assert_ne!(&first[..512], &next[..512]);
        assert_eq!(&first[512..], &next[512..]);
    }

    #[test]
    fn wide_calendar_centers_month_year_and_weekday_beside_the_badge() {
        for (language, month, weekday) in [
            ("nl", "OKT 2026", "Donderdag"),
            ("en", "OCT 2026", "Thursday"),
            ("other", "OCT 2026", "Thursday"),
        ] {
            let settings = json!({
                "font": "tiny",
                "language": language,
                "color": [1, 2, 3],
                "accent": [5, 6, 7]
            });
            let calendar = Calendar::new(&settings, (64, 16));
            let pixels = frame(&calendar, "2026-10-01T23:00:00+01:00");
            let width = (weekday.len() * 4 - 1) as u32;
            let left = (64 - 16 - 3 - width) / 2;
            assert_eq!(pixels[(4 * 64 + left) as usize], [5, 6, 7, 255]);
            let mut expected = vec![[0, 0, 0, 255]; 1024];
            for (line, text, color) in [(0, month, [5, 6, 7]), (8, weekday, [1, 2, 3])] {
                let area = (left + 19, line, width, 8);
                Strip::for_font(text, &settings, 5).center(&mut expected, 64, area, color);
            }
            for (actual, expected) in pixels
                .as_chunks::<64>()
                .0
                .iter()
                .zip(expected.as_chunks::<64>().0)
            {
                let end = (left + 16) as usize;
                assert_eq!(&actual[end..], &expected[end..], "{language}");
            }
        }
    }

    #[test]
    fn polish_wednesday_uses_unicode_initials_and_the_short_name_on_square_panels() {
        let date = "2026-03-04T12:00:00+01:00";
        let settings = json!({"font": "tiny", "language": "pl"});
        for (size, area, label) in [
            ((64, 16), (26, 8, 31, 8), "Środa"),
            ((32, 32), (0, 25, 32, 7), "ŚR"),
        ] {
            let actual = frame(&Calendar::new(&settings, size), date);
            let mut expected = vec![[0, 0, 0, 255]; actual.len()];
            Strip::for_font(label, &settings, 5).center(
                &mut expected,
                size.0,
                area,
                [211, 255, 242],
            );
            for y in area.1..area.1 + area.3 {
                let i = (y * size.0 + area.0) as usize;
                let end = i + area.2 as usize;
                assert_eq!(&actual[i..end], &expected[i..end], "{label}");
            }
        }
    }

    #[test]
    fn march_uses_the_dutch_month_abbreviation() {
        let settings = json!({"font": "tiny", "language": "nl"});
        let pixels = frame(
            &Calendar::new(&settings, (32, 8)),
            "2026-03-01T12:00:00+01:00",
        );
        let mut expected = vec![[0, 0, 0, 255]; 256];
        Strip::for_font("1 MRT", &settings, 5).center(
            &mut expected,
            32,
            (0, 0, 32, 8),
            [211, 255, 242],
        );
        assert_eq!(pixels, expected);
    }

    #[test]
    fn square_and_portrait_keep_day_digits_and_three_rows_while_short_panels_use_text() {
        let settings = json!({"font": "tiny", "language": "nl"});
        let date = "2024-02-29T13:00:00+01:00";
        for (w, h, badge) in [(32, 32, 10), (16, 64, 16), (24, 24, 10)] {
            let pixels = frame(&Calendar::new(&settings, (w, h)), date);
            let offset = ((1 + badge) * w) as usize;
            assert!(pixels[..offset].contains(&[27, 36, 50, 255]));
            let line = (h - badge - 1) / 3;
            let rows = pixels[offset..].chunks_exact((line * w) as usize);
            assert_eq!(rows.len(), 3);
            for (row, label) in rows.zip(["FEB", "2024", "DON"]) {
                let mut expected = vec![[0, 0, 0, 255]; row.len()];
                let text = Strip::for_font(label, &settings, line.min(5));
                text.center(&mut expected, w, (0, 0, w, line), [211, 255, 242]);
                assert_eq!(row, expected, "{w}x{h} {label}");
            }
        }
        let pixels = frame(&Calendar::new(&settings, (32, 8)), date);
        let mut expected = vec![[0, 0, 0, 255]; 256];
        Strip::for_font("29 FEB", &settings, 5).center(
            &mut expected,
            32,
            (0, 0, 32, 8),
            [211, 255, 242],
        );
        assert_eq!(pixels, expected);
    }

    #[test]
    fn size_limit_and_font_apply_to_calendar_text_without_changing_badge_colors() {
        let date = "2026-12-17T00:00:00Z";
        let render = |font, size| {
            let settings = json!({"font": font, "size": size});
            for canvas in [(1, 1), (9, 24), (10, 24), (35, 23), (36, 12)] {
                frame(&Calendar::new(&settings, canvas), date);
            }
            let pixels = frame(&Calendar::new(&settings, (128, 32)), date);
            assert!(pixels.contains(&[255, 99, 125, 255]));
            assert!(pixels.contains(&[237, 236, 244, 255]));
            pixels
        };
        assert_ne!(render("tiny", 0), render("tiny", 5));
        assert_ne!(render("medium", 0), render("tiny5", 0));
        assert_eq!(render("system:Missing Face 5897830", 0), render("hack", 0));
    }
}
