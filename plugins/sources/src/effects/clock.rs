use super::Pixel;
use crate::{
    draw_label,
    pixel_fonts::{CLOCK_FONTS, Face},
    text::{Layout, Lettering, Strip},
};
use chrono::{Local, Timelike};
use pixel_core::Source;
use serde_json::Value;
use std::sync::Mutex;

pub(super) mod date;
mod formatted;
pub(crate) use formatted::ClockFont;
pub(super) use formatted::prepare;

pub(crate) fn time_text(
    hour: u32,
    minute: u32,
    second: u32,
    hour24: bool,
    seconds: bool,
    blink: bool,
) -> String {
    let hour = if hour24 { hour } else { (hour + 11) % 12 + 1 };
    let mark = if blink && second % 2 == 1 { ' ' } else { ':' };
    if seconds {
        format!("{hour:02}{mark}{minute:02}{mark}{second:02}")
    } else {
        format!("{hour:02}{mark}{minute:02}")
    }
}

type Area = (u32, u32, u32, u32);
const GLYPHS: [&str; 11] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", ":"];

pub(super) struct Clock {
    size: (u32, u32),
    inner: Area,
    origin: (i32, i32),
    glyphs: [Strip; 11],
    cells: [Area; 8],
    lettering: Lettering,
    transparent: bool,
    hour24: bool,
    seconds: bool,
    blink: bool,
    cache: Mutex<Frame>,
}

struct Frame {
    time: Option<(u32, u32, u32)>,
    pixels: Vec<Pixel>,
}

struct Row {
    glyphs: [Strip; 11],
    digit: u32,
    colon: u32,
    gap: i32,
}

impl Row {
    fn width(&self, groups: u32) -> u32 {
        let body = 2 * groups * self.digit + (groups - 1) * self.colon;
        body.saturating_add_signed((3 * groups - 2) as i32 * self.gap)
    }

    fn new(glyphs: [Strip; 11], gap: u32, layout: Layout) -> Self {
        let mut digit = glyphs[..10].iter().map(|g| g.width as u32).max().unwrap();
        let mut colon = glyphs[10].width as u32;
        if layout.mono {
            digit = digit.max(colon);
            colon = digit;
        }
        let gap = (gap as i32 + layout.spacing).max(1 - digit.min(colon) as i32);
        Self {
            glyphs,
            digit,
            colon,
            gap,
        }
    }

    fn limit_spacing(mut self, groups: u32, w: u32) -> Self {
        if self.width(groups) > w && self.gap > 0 {
            let body = 2 * groups * self.digit + (groups - 1) * self.colon;
            self.gap = (w.saturating_sub(body) / (3 * groups - 2)) as i32;
        }
        self
    }

    fn fit(settings: &Value, groups: u32, w: u32, h: u32) -> Self {
        let size = settings["size"].as_u64().unwrap_or(0).min(256) as u32;
        let layout = Layout::new(settings);
        let classic = !settings["font"].as_str().is_some_and(|font| {
            font.starts_with("system:") || CLOCK_FONTS[1..].iter().any(|&(name, _)| font == name)
        });
        if classic {
            let slots = 3 * groups - 2;
            let units = if layout.mono {
                12 * groups - 5
            } else {
                10 * groups - 3
            };
            let available = w.saturating_add_signed(-(slots as i32) * layout.spacing);
            let scale = (available / units).max(u32::from(w >= units)).min(h / 5);
            let scale = if size == 0 {
                scale
            } else {
                scale.min(size / 5)
            };
            if scale > 0 {
                let mut scale = scale;
                loop {
                    let row = Self::new(GLYPHS.map(|ch| classic_glyph(ch, scale)), scale, layout);
                    if row.width(groups) <= w || scale == 1 {
                        return row.limit_spacing(groups, w);
                    }
                    scale -= 1;
                }
            }
        }

        let bitmap = Face::from_settings(settings).map(|face| face.dimensions().1 as u32);
        let row = |px| {
            let glyphs = GLYPHS.map(|ch| Strip::for_font(ch, settings, px));
            let gap = bitmap.map_or(0, |base| ((px + base / 2) / base).max(1));
            Self::new(glyphs, gap, layout)
        };
        let mut high = (h * 2).min(w / groups).clamp(1, 256);
        if size > 0 {
            high = high.min(size);
        }
        let mut low = 1;
        while low < high {
            let mid = (low + high).div_ceil(2);
            let candidate = row(mid);
            if candidate.width(groups) <= w && candidate.glyphs.iter().all(|g| g.height as u32 <= h)
            {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        let grid = bitmap.unwrap_or(if settings["font"] == "tiny5" { 8 } else { 1 });
        row(if size == 0 && low >= grid {
            low / grid * grid
        } else {
            low
        })
        .limit_spacing(groups, w)
    }
}

fn classic_glyph(ch: &str, scale: u32) -> Strip {
    let w = if ch == ":" { scale } else { 3 * scale };
    let h = 5 * scale;
    let mut pixels = vec![[0; 4]; (w * h) as usize];
    draw_label(&mut pixels, w, (0, 0, w, h), ch, [255; 3]);
    Strip {
        width: w as i32,
        height: h as i32,
        mask: pixels.into_iter().map(|p| p[3]).collect(),
    }
}

fn fit_axis(length: u32, minimum: u32, (before, after): (i32, i32)) -> (u32, i32) {
    let padding = before + after;
    let available = padding.min(length.saturating_sub(minimum) as i32);
    (
        length - available as u32,
        available * before / padding.max(1) - before,
    )
}

impl Clock {
    pub(super) fn new(settings: &Value, size: (u32, u32)) -> Self {
        let seconds = settings["seconds"] == true;
        let groups = if seconds { 3 } else { 2 };
        let stacked = size.0 < 24 && size.1 >= 20;
        let rows = if stacked { groups } else { 1 };
        let row_groups = groups / rows;
        let lettering = Lettering::new(settings, [211, 255, 242]);
        let [horizontal, vertical] = lettering.padding();
        let (w, x0) = fit_axis(size.0, 10 * row_groups - 3, horizontal);
        let (h, y0) = fit_axis(size.1, 11 * rows - 6, vertical);
        let row_height = (h - (rows - 1) * 6) / rows;
        let mut row = Row::fit(settings, row_groups, w, row_height);
        let left = w.saturating_sub(row.width(row_groups)) / 2;
        let tallest = row.glyphs.iter().map(|g| g.height as u32).max().unwrap();
        let top = if stacked {
            0
        } else {
            h.saturating_sub(tallest) / 2
        };
        if stacked {
            row.glyphs[10] = classic_glyph(":", 1);
        }
        let mut cells = [(0, 0, 0, 0); 8];
        let mut x = left;
        for i in 0..groups {
            let line = i / row_groups;
            let y = line * (h + 6) / rows;
            let bottom = (line + 1) * (h + 6) / rows - 6;
            let index = 3 * i as usize;
            if i > 0 {
                if stacked {
                    cells[index - 1] = (0, y - 5, w, 5);
                    x = left;
                } else {
                    let width = row.colon;
                    cells[index - 1] = (x, y, width.min(w.saturating_sub(x)), h);
                    x += width.saturating_add_signed(row.gap);
                }
            }
            for cell in &mut cells[index..index + 2] {
                *cell = (x, y, row.digit.min(w.saturating_sub(x)), bottom - y);
                x += row.digit.saturating_add_signed(row.gap);
            }
        }
        Self {
            size,
            inner: (left, top, w - 2 * left, h - 2 * top),
            origin: (x0 + left as i32, y0 + top as i32),
            glyphs: row.glyphs,
            cells,
            lettering,
            transparent: settings["transparent"] == true,
            hour24: settings["hour24"] != false,
            seconds,
            blink: settings["blink"] != false,
            cache: Mutex::new(Frame {
                time: None,
                pixels: vec![[0; 4]; (size.0 * size.1) as usize],
            }),
        }
    }

    pub(super) fn paint_time(&self, pixels: &mut [Pixel], hour: u32, minute: u32, second: u32) {
        let tick = if self.seconds {
            second
        } else if self.blink {
            second % 2
        } else {
            0
        };
        let time = (hour, minute, tick);
        let mut frame = self.cache.lock().unwrap();
        if frame.time != Some(time) {
            let text = time_text(hour, minute, second, self.hour24, self.seconds, self.blink);
            self.render(&mut frame.pixels, &text);
            frame.time = Some(time);
        }
        pixels.copy_from_slice(&frame.pixels);
    }

    fn render(&self, pixels: &mut [Pixel], text: &str) {
        let (left, top, w, h) = self.inner;
        pixels[..(w * h) as usize].fill([0; 4]);
        for (byte, (x, y, cw, ch)) in text.bytes().zip(self.cells) {
            let index = match byte {
                b'0'..=b'9' => (byte - b'0') as usize,
                b':' => 10,
                _ => continue,
            };
            let area = (
                x.saturating_sub(left),
                y.saturating_sub(top),
                cw.min(w),
                ch.min(h),
            );
            self.glyphs[index].center(pixels, w, area, [255; 3]);
        }
        let mut strip = Strip {
            width: w as i32,
            height: h as i32,
            mask: pixels[..(w * h) as usize].iter().map(|p| p[3]).collect(),
        };
        pixels.fill([0; 4]);
        let style = self.lettering.prepare(&mut strip);
        style.paint(&strip, pixels, self.size, self.origin);
        if !self.transparent {
            black_background(pixels);
        }
    }
}

fn black_background(pixels: &mut [Pixel]) {
    for [r, g, b, a] in pixels {
        for channel in [r, g, b] {
            *channel = (u16::from(*channel) * u16::from(*a) / 255) as u8;
        }
        *a = 255;
    }
}

impl Source for Clock {
    fn paint(&self, _ms: u64, pixels: &mut [Pixel]) {
        let now = Local::now();
        self.paint_time(pixels, now.hour(), now.minute(), now.second());
    }

    fn requires_live_input(&self) -> bool {
        true
    }

    fn retained_bytes(&self) -> usize {
        self.glyphs
            .iter()
            .map(|glyph| glyph.mask.capacity())
            .sum::<usize>()
            + self.cache.lock().unwrap().pixels.capacity() * size_of::<Pixel>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_core::{Control, Registry};
    use serde_json::json;
    use std::collections::HashSet;

    #[test]
    fn adjustable_clock_spacing_includes_both_sides_of_the_separator() {
        let mut cfg = json!({
            "font": "classic",
            "size": 10,
            "letter_spacing": 2,
            "transparent": true
        });
        let clock = Clock::new(&cfg, (64, 16));
        let widths = |clock: &Clock| {
            clock.cells[..5]
                .iter()
                .map(|area| area.2)
                .collect::<Vec<_>>()
        };
        assert_eq!(widths(&clock), [6, 6, 2, 6, 6]);
        for cells in clock.cells[..5].windows(2) {
            assert_eq!(cells[1].0 - cells[0].0 - cells[0].2, 4);
        }
        cfg["monospace"] = true.into();
        let mono = Clock::new(&cfg, (64, 16));
        assert_eq!(widths(&mono), [6; 5]);
        for spacing in [-999, 999] {
            cfg["letter_spacing"] = spacing.into();
            for &(font, _) in CLOCK_FONTS {
                cfg["font"] = font.into();
                for (w, h) in [(1, 1), (64, 16), (16, 64)] {
                    let mut pixels = vec![[0; 4]; (w * h) as usize];
                    Clock::new(&cfg, (w, h)).paint_time(&mut pixels, 8, 8, 0);
                    if w > 1 {
                        assert!(pixels.iter().any(|p| p[3] > 0), "{font} {spacing} {w}");
                    }
                }
            }
        }
    }

    #[test]
    fn clock_matches_styled_text_and_composites_the_background_last() {
        let mut registry = Registry::default();
        crate::register(&mut registry).unwrap();
        for edges in ["smooth", "crisp", "dither"] {
            let mut settings = json!({
                "text": "08:19",
                "font": "tiny",
                "size": 5,
                "edges": edges,
                "opacity": 50,
                "color": [255, 0, 0],
                "outline": 1,
                "outline_color": [0, 255, 0],
                "shadow": true,
                "shadow_color": [0, 0, 255],
                "shadow_size": 1,
                "shadow_x": -2,
                "shadow_y": 2,
                "transparent": true
            });
            let size = (64, 16);
            let mut expected = [[0; 4]; 1024];
            registry
                .prepare("text", &settings, size)
                .unwrap()
                .paint(0, &mut expected);
            let alpha = if edges == "dither" { 255 } else { 128 };
            for color in [[255, 0, 0, alpha], [0, 255, 0, alpha], [0, 0, 255, alpha]] {
                assert!(expected.contains(&color));
            }
            let mut pixels = [[42; 4]; 1024];
            let clock = Clock::new(&settings, size);
            clock.paint_time(&mut pixels, 8, 19, 0);
            assert_eq!(pixels, expected);
            clock.paint_time(&mut pixels, 8, 19, 1);
            assert_ne!(pixels, expected);
            for (i, pixel) in pixels.iter().enumerate() {
                if !(25..37).contains(&(i % 64)) {
                    assert_eq!(*pixel, expected[i]);
                }
            }
            clock.paint_time(&mut pixels, 8, 19, 2);
            assert_eq!(pixels, expected);
            settings["transparent"] = false.into();
            Clock::new(&settings, size).paint_time(&mut pixels, 8, 19, 0);
            for ([r, g, b, a], pixel) in expected.into_iter().zip(pixels) {
                assert_eq!(pixel, [r.min(a), g.min(a), b.min(a), 255]);
            }
        }
    }

    #[test]
    fn oversized_decoration_clips_safely_without_moving_the_digits_off_screen() {
        let settings = json!({
            "outline": 3,
            "shadow": true,
            "shadow_size": 8,
            "shadow_x": -8,
            "shadow_y": 8,
            "transparent": true,
            "seconds": true,
            "color": [255, 0, 0]
        });
        for (w, h) in [(1, 1), (16, 64), (64, 16), (32, 32), (20, 20)] {
            let mut pixels = vec![[0; 4]; (w * h) as usize];
            let clock = Clock::new(&settings, (w, h));
            clock.paint_time(&mut pixels, 8, 8, 8);
            if w > 1 {
                assert!(pixels.iter().any(|p| p[0] > 0), "{w}x{h}");
            }
        }
    }

    #[test]
    fn missing_fields_preserve_classic_pixels_and_layout() {
        let rgb = [13, 253, 140];
        for (w, h) in [(19, 7), (64, 16), (32, 32), (16, 64)] {
            let clock = Clock::new(&json!({"color": rgb, "transparent": true}), (w, h));
            for second in [0, 1] {
                let mut expected = vec![[0; 4]; (w * h) as usize];
                if w == 16 {
                    draw_label(&mut expected, w, (0, 0, w, 29), "23", rgb);
                    draw_label(&mut expected, w, (0, 35, w, 29), "57", rgb);
                    if second == 0 {
                        draw_label(&mut expected, w, (0, 30, w, 5), ":", rgb);
                    }
                } else {
                    let value = if second == 0 { "23:57" } else { "23 57" };
                    draw_label(&mut expected, w, (0, 0, w, h), value, rgb);
                }
                let mut pixels = vec![[42; 4]; expected.len()];
                clock.paint_time(&mut pixels, 23, 57, second);
                assert_eq!(pixels, expected, "{w}x{h}");
            }
        }
    }

    #[test]
    fn clock_offers_every_text_font_and_keeps_each_live() {
        let mut registry = Registry::default();
        crate::register(&mut registry).unwrap();
        let choices = |id| {
            let font = registry
                .get(id)
                .unwrap()
                .fields
                .iter()
                .find(|f| f.key == "font")
                .unwrap();
            let Control::Choice(fonts) = font.kind else {
                panic!("font picker")
            };
            fonts
        };
        assert!(registry.is_live("clock"));
        assert_eq!(&choices("clock")[1..], choices("text"));
        let mut faces = HashSet::new();
        for &(name, _) in choices("clock") {
            let settings = json!({"font": name, "transparent": true, "freeze": true});
            let source = registry.prepare("clock", &settings, (64, 16)).unwrap();
            assert!(source.requires_live_input() && source.animated());
            assert!(source.duration_ms().is_none() && source.retained_bytes() > 0);
            let clock = Clock::new(&settings, (64, 16));
            let mut pixels = vec![[0; 4]; 1024];
            clock.paint_time(&mut pixels, 23, 58, 2);
            assert!(pixels.contains(&[0; 4]));
            assert!(faces.insert(pixels), "duplicate clock face {name}");
        }
    }

    #[test]
    fn automatic_sizes_keep_all_digits_and_both_separators_in_view() {
        for &(font, _) in CLOCK_FONTS {
            for (w, h) in [(64, 16), (32, 32), (16, 64), (19, 7), (20, 20)] {
                let settings = json!({"font": font, "seconds": true, "transparent": true});
                let clock = Clock::new(&settings, (w, h));
                let mut pixels = vec![[0; 4]; (w * h) as usize];
                clock.paint_time(&mut pixels, 8, 8, 8);
                for (i, (x, y, cw, ch)) in clock.cells.into_iter().enumerate() {
                    let glyphs = if i % 3 == 2 {
                        &clock.glyphs[10..]
                    } else {
                        &clock.glyphs[..10]
                    };
                    assert!(x + cw <= w && y + ch <= h, "{font} {w}x{h} cell {i}");
                    assert!(
                        glyphs
                            .iter()
                            .all(|g| g.width as u32 <= cw && g.height as u32 <= ch),
                        "{font} {w}x{h} cell {i}"
                    );
                    assert!(
                        (y..y + ch)
                            .any(|row| (x..x + cw)
                                .any(|col| pixels[(row * w + col) as usize][3] > 0)),
                        "empty {font} {w}x{h} cell {i}"
                    );
                }
            }
        }
    }

    #[test]
    fn manual_sizes_use_text_masks_and_fit_small_canvases() {
        for &(font, _) in &CLOCK_FONTS[1..] {
            let settings = json!({"font": font, "size": 8, "seconds": true});
            let clock = Clock::new(&settings, (128, 32));
            for (glyph, text) in clock.glyphs.iter().zip(GLYPHS) {
                assert_eq!(
                    glyph.mask,
                    Strip::for_font(text, &settings, 8).mask,
                    "{font} {text}"
                );
            }
            let small = Clock::new(&settings, (1, 1));
            small.paint_time(&mut [[0; 4]], 23, 59, 59);
        }
    }

    #[test]
    fn unavailable_system_face_uses_the_same_fallback_as_text() {
        let settings = json!({"font": "system:Missing Face 5897830", "size": 12});
        let clock = Clock::new(&settings, (64, 16));
        let hack = Strip::for_font("3", &json!({"font": "hack"}), 12);
        assert_eq!(clock.glyphs[3].mask, hack.mask);
    }

    #[test]
    fn time_format_handles_midnight_noon_and_optional_blinking() {
        assert_eq!(time_text(0, 1, 2, false, false, true), "12:01");
        assert_eq!(time_text(12, 1, 2, false, true, true), "12:01:02");
        assert_eq!(time_text(23, 5, 1, false, true, false), "11:05:01");
        assert_eq!(time_text(23, 5, 1, true, true, true), "23 05 01");
        let settings = json!({
            "font": "arcade",
            "seconds": true,
            "hour24": false,
            "blink": false
        });
        let clock = Clock::new(&settings, (64, 16));
        let mut pixels = [[0; 4]; 1024];
        clock.paint_time(&mut pixels, 23, 5, 1);
        let mut expected = [[0; 4]; 1024];
        clock.paint_time(&mut expected, 11, 5, 1);
        assert_eq!(pixels, expected);
        clock.paint_time(&mut expected, 11, 5, 2);
        assert_ne!(pixels, expected);
    }
}
