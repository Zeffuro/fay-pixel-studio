use super::{Clock, Layout, Lettering, Pixel, Strip, black_background};
use crate::{
    pixel_fonts::Face,
    text::{DEFAULT_PATTERN, clock_pattern, system_font},
};
use anyhow::Result;
use chrono::{DateTime, FixedOffset, Local, Timelike};
use pixel_core::Source;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub(crate) fn prepare(settings: &Value, size: (u32, u32)) -> Result<Box<dyn Source>> {
    pixel_core::validate_size(size)?;
    let pattern = match settings["format"].as_str() {
        Some("weekday_time") => DEFAULT_PATTERN,
        Some("weekday") => "%A",
        Some("date") => "%d-%m-%Y",
        Some("date_time") => "%d %b %H:%M",
        Some("custom") => settings["pattern"].as_str().unwrap_or(DEFAULT_PATTERN),
        _ => return Ok(Box::new(Clock::new(settings, size))),
    };
    Ok(Box::new(FormattedClock::new(settings, size, pattern)))
}

struct FormattedClock {
    size: (u32, u32),
    pattern: String,
    font: ClockFont,
    lettering: Lettering,
    blink: bool,
    language: &'static str,
    transparent: bool,
    cache: Mutex<Frame>,
}

struct Frame {
    tick: Option<(i64, FixedOffset)>,
    pixels: Vec<Pixel>,
}

pub(crate) struct ClockFont {
    settings: Value,
    font: Option<Arc<fontdue::Font>>,
    layout: Layout,
    limit: u32,
}

impl ClockFont {
    pub(crate) fn new(settings: &Value) -> Self {
        // Classic only contains digits. Its companion 3×5 face also covers the alphabet.
        let face = settings["font"]
            .as_str()
            .filter(|&f| f != "classic")
            .unwrap_or("tiny");
        Self {
            settings: json!({"font": face}),
            font: system_font(settings),
            layout: Layout::new(settings),
            limit: settings["size"].as_u64().unwrap_or(0).min(256) as u32,
        }
    }

    pub(crate) fn retained_bytes(&self) -> usize {
        self.settings["font"].as_str().map_or(0, str::len)
    }

    pub(crate) fn fit(&self, text: &str, (width, height): (u32, u32), hide_colons: bool) -> Strip {
        let count = text.chars().take(300).count().max(1) as u32;
        let mut layout = Layout {
            hide_colons,
            ..self.layout
        };
        if count > 1 {
            let space = width.saturating_sub(count * 2) / (count - 1);
            layout.spacing = layout.spacing.min(space as i32);
        }
        let strip = |px| layout.strip(text, &self.settings, px, self.font.as_deref());
        let mut low = 1;
        let mut high = (height * 2).min(width * 3 / count + 16).clamp(1, 256);
        if self.limit != 0 {
            high = high.min(self.limit);
        }
        while low < high {
            let mid = (low + high).div_ceil(2);
            let candidate = strip(mid);
            if candidate.width as u32 <= width && candidate.height as u32 <= height {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        let grid = Face::from_settings(&self.settings)
            .map(|face| face.dimensions().1 as u32)
            .unwrap_or(if self.settings["font"] == "tiny5" {
                8
            } else {
                1
            });
        if self.limit == 0 && low >= grid {
            low = low / grid * grid;
        }
        strip(low)
    }
}

impl FormattedClock {
    fn new(settings: &Value, size: (u32, u32), pattern: &str) -> Self {
        Self {
            size,
            pattern: pattern.chars().take(300).collect(),
            font: ClockFont::new(settings),
            lettering: Lettering::new(settings, [211, 255, 242]),
            blink: settings["blink"] != false,
            language: crate::text::calendar::selected(settings),
            transparent: settings["transparent"] == true,
            cache: Mutex::new(Frame {
                tick: None,
                pixels: vec![[0; 4]; (size.0 * size.1) as usize],
            }),
        }
    }

    fn fit(&self, text: &str, hide_colons: bool) -> Strip {
        let [(left, right), (top, bottom)] = self.lettering.padding();
        let (w, h) = self.size;
        let count = text.chars().take(300).count().max(1) as u32;
        let width = w
            .saturating_sub((left + right) as u32)
            .max(w.min(count * 2));
        let height = h.saturating_sub((top + bottom) as u32).max(h.min(5));
        self.font.fit(text, (width, height), hide_colons)
    }

    fn paint_at(&self, now: DateTime<FixedOffset>, pixels: &mut [Pixel]) {
        let tick = (now.timestamp(), *now.offset());
        let mut frame = self.cache.lock().unwrap();
        if frame.tick != Some(tick) {
            let text = clock_pattern(now, &self.pattern, self.language);
            let mut strip = self.fit(&text, self.blink && now.second() % 2 == 1);
            let style = self.lettering.prepare(&mut strip);
            frame.pixels.fill([0; 4]);
            let origin = (
                (self.size.0 as i32 - style.width).div_euclid(2),
                (self.size.1 as i32 - style.height).div_euclid(2),
            );
            style.paint(&strip, &mut frame.pixels, self.size, origin);
            if !self.transparent {
                black_background(&mut frame.pixels);
            }
            frame.tick = Some(tick);
        }
        pixels.copy_from_slice(&frame.pixels);
    }
}

impl Source for FormattedClock {
    fn paint(&self, _ms: u64, pixels: &mut [Pixel]) {
        self.paint_at(Local::now().fixed_offset(), pixels);
    }

    fn requires_live_input(&self) -> bool {
        true
    }

    fn retained_bytes(&self) -> usize {
        self.pattern.capacity()
            + self.font.retained_bytes()
            + self.cache.lock().unwrap().pixels.capacity() * size_of::<Pixel>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_weekdays_refresh_across_midnight_and_blink_without_reflow() -> Result<()> {
        let before = DateTime::parse_from_rfc3339("2021-01-01T23:59:59+01:00")?;
        let now = DateTime::parse_from_rfc3339("2021-01-02T00:00:00+01:00")?;
        let mut a = [[0; 4]; 1024];
        let mut b = a;
        for font in ["classic", "tiny5", "hack", "medium"] {
            let settings = json!({
                "font": font,
                "letter_spacing": 1,
                "transparent": true,
                "color": [20, 140, 80]
            });
            let weekday = FormattedClock::new(&settings, (64, 16), "%A");
            weekday.paint_at(before, &mut a);
            weekday.paint_at(now, &mut b);
            assert_ne!(a, b);
            FormattedClock::new(&settings, (64, 16), "Saturday").paint_at(now, &mut a);
            assert_eq!(a, b);
            let mut dutch = settings.clone();
            dutch["language"] = "nl".into();
            FormattedClock::new(&dutch, (64, 16), "%A").paint_at(now, &mut b);
            assert_ne!(a, b);
            FormattedClock::new(&settings, (64, 16), "zaterdag").paint_at(now, &mut a);
            assert_eq!(a, b);
            let clock = FormattedClock::new(&settings, (64, 16), DEFAULT_PATTERN);
            clock.paint_at(now, &mut a);
            clock.paint_at(now + chrono::Duration::seconds(1), &mut b);
            assert_ne!(a, b, "{font}");
            assert!(b.iter().any(|p| p[3] > 0));
            for (on, off) in a.into_iter().zip(b) {
                assert!(on == off || off[3] == 0, "{font}");
            }
        }
        Ok(())
    }

    #[test]
    fn all_clock_presets_are_live_and_paint_styled_pixels() -> Result<()> {
        let mut registry = pixel_core::Registry::default();
        crate::register(&mut registry)?;
        for format in [
            "time",
            "weekday_time",
            "weekday",
            "date",
            "date_time",
            "custom",
        ] {
            let settings = json!({
                "format": format,
                "color": [255, 0, 0],
                "opacity": 50,
                "pattern": "%d %a"
            });
            let clock = registry.prepare("clock", &settings, (64, 16))?;
            assert!(clock.requires_live_input());
            let mut pixels = [[0; 4]; 1024];
            clock.paint(0, &mut pixels);
            assert!(pixels.iter().all(|p| p[3] == 255));
            assert!(pixels.contains(&[128, 0, 0, 255]), "{format}");
        }
        Ok(())
    }
}
