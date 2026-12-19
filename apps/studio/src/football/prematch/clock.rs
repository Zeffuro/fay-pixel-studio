use super::Clock;
use pixel_core::{Layer, Scene};
use pixel_sources::label_mask;
use serde_json::json;

pub(super) fn countdown(seconds: i64, size: (u32, u32), style: &Clock) -> Scene {
    let seconds = seconds.max(0);
    let minutes = seconds / 60 % 60;
    let tail = seconds % 60;
    let name = if seconds >= 3600 {
        format!("{:02}:{minutes:02}:{tail:02}", seconds / 3600)
    } else {
        format!("{minutes:02}:{tail:02}")
    };
    let (width, height) = size;
    let mut layers = Vec::new();
    let top = if width <= 24 && height >= 20 {
        let rows = if seconds >= 3600 { 4 } else { 3 };
        let step = height / rows;
        for (i, part) in name.split_inclusive(':').enumerate() {
            let band = Band {
                width,
                top: (i as u32 + 1) * step,
                height: step,
            };
            band.add(&mut layers, part, style, style.color);
        }
        step
    } else {
        let top = if height >= 12 { 7.min(height / 2) } else { 0 };
        let band = Band {
            width,
            top,
            height: height - top,
        };
        band.add(&mut layers, &name, style, style.color);
        top
    };
    if top > 0 {
        let band = Band {
            width,
            top: 0,
            height: top,
        };
        band.caption(&mut layers, style);
    }
    Scene { name, layers }
}

#[derive(Clone, Copy)]
struct Band {
    width: u32,
    top: u32,
    height: u32,
}

impl Band {
    fn fit(self, text: &str, style: &Clock) -> u32 {
        let limit = if style.size == 0 {
            64
        } else {
            u32::from(style.size).min(64)
        };
        let mut high = limit.min(2 * self.height);
        let mut best = 0;
        while best < high {
            let px = (best + high).div_ceil(2);
            let (width, height, _) = label_mask(text, &style.font, px);
            if width <= self.width && height <= self.height {
                best = px;
            } else {
                high = px - 1;
            }
        }
        let grid = match style.font.as_str() {
            "tiny" => 5,
            "medium" => 7,
            "tiny5" => 8,
            "arcade" => 12,
            _ => 1,
        };
        if style.size == 0 && best >= grid {
            best / grid * grid
        } else {
            best
        }
    }

    fn add(self, layers: &mut Vec<Layer>, text: &str, style: &Clock, color: [u8; 3]) {
        let px = self.fit(text, style);
        if px == 0 {
            return;
        }
        let settings = json!({"text": text, "font": style.font, "size": px, "color": color});
        let mut layer = Layer::new("text", settings);
        layer.origin[1] = self.top as i32;
        layer.size = Some((self.width, self.height));
        layers.push(layer);
    }

    fn caption(self, layers: &mut Vec<Layer>, style: &Clock) {
        let caption = style
            .caption
            .split_whitespace()
            .take(300)
            .flat_map(|word| word.chars().chain([' ']))
            .take(300)
            .collect::<String>();
        let caption = caption.trim_end();
        if caption.is_empty() {
            return;
        }
        // A single caption line on a portrait panel can shrink to just one pixel high.
        if self.height >= 10
            && self.fit(caption, style) < 4
            && let Some((at, _)) = caption
                .match_indices(' ')
                .min_by_key(|(i, _)| i.abs_diff(caption.len() / 2))
        {
            let half = self.height / 2;
            let first = Band {
                height: half,
                ..self
            };
            let last = Band {
                top: half,
                height: self.height - half,
                ..self
            };
            first.add(layers, &caption[..at], style, style.accent);
            last.add(layers, &caption[at + 1..], style, style.accent);
        } else {
            self.add(layers, caption, style, style.accent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_core::{Canvas, Registry};

    fn clock(font: &str, size: u8, caption: &str) -> Clock {
        Clock {
            caption: caption.into(),
            font: font.into(),
            size,
            color: [0, 255, 0],
            accent: [255, 0, 0],
        }
    }

    fn check_frame(scene: &Scene, size: (u32, u32), style: &Clock, rows: &[(&str, u32, u32)]) {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry).unwrap();
        let prepared = scene.prepare(&registry, size).unwrap();
        assert!(!prepared.animated());
        let mut canvas = Canvas::default();
        prepared.render(0, &mut canvas);
        assert_eq!(scene.layers.len(), rows.len());
        let mut expected = vec![[0; 3]; (size.0 * size.1) as usize];
        for (layer, &(text, top, height)) in scene.layers.iter().zip(rows) {
            assert_eq!(layer.settings["text"], text);
            assert_eq!(layer.settings["font"], style.font);
            let px = layer.settings["size"].as_u64().unwrap() as u32;
            assert!((1..=64).contains(&px) && (style.size == 0 || px <= u32::from(style.size)));
            let (w, h, mask) = label_mask(text, &style.font, px);
            assert!(w <= size.0 && h <= height, "{text} {size:?} {w}×{h}");
            assert!(mask.iter().any(|&a| a > 0));
            let left = (size.0 - w) / 2;
            let y = top + (height - h) / 2;
            for row in 0..h {
                for col in 0..w {
                    let alpha = mask[(row * w + col) as usize];
                    let pixel = if text.starts_with(|c: char| c.is_ascii_digit()) {
                        [0, alpha, 0]
                    } else {
                        [alpha, 0, 0]
                    };
                    expected[((y + row) * size.0 + left + col) as usize] = pixel;
                }
            }
        }
        assert_eq!(canvas.rgb, expected);
    }

    #[test]
    fn wide_and_square_rows_fit_even_with_oversized_fonts() {
        for font in ["medium", "tiny", "tiny5", "arcade", "hack"] {
            let style = clock(font, 64, "KICKOFF");
            for (size, top) in [
                ((64, 16), 7),
                ((32, 32), 7),
                ((25, 20), 7),
                ((24, 19), 7),
                ((64, 12), 6),
            ] {
                let scene = countdown(360_042, size, &style);
                assert_eq!(scene.name, "100:00:42");
                check_frame(
                    &scene,
                    size,
                    &style,
                    &[("100:00:42", top, size.1 - top), ("KICKOFF", 0, top)],
                );
            }
        }
    }

    #[test]
    fn portrait_places_colons_on_the_preceding_row_and_wraps_a_narrow_caption() {
        let style = clock("medium", 0, "AFTRAP OVER");
        let size = (16, 64);
        let scene = countdown(3723, size, &style);
        assert_eq!(scene.name, "01:02:03");
        check_frame(
            &scene,
            size,
            &style,
            &[
                ("01:", 16, 16),
                ("02:", 32, 16),
                ("03", 48, 16),
                ("AFTRAP", 0, 8),
                ("OVER", 8, 8),
            ],
        );
        let style = clock("tiny", 0, "IN");
        let size = (24, 20);
        let scene = countdown(3599, size, &style);
        assert_eq!(scene.name, "59:59");
        check_frame(
            &scene,
            size,
            &style,
            &[("59:", 6, 6), ("59", 12, 6), ("IN", 0, 6)],
        );
    }

    #[test]
    fn compact_clock_keeps_the_requested_size_and_omits_the_caption() {
        let style = clock("tiny", 5, "IN");
        let size = (64, 11);
        let scene = countdown(-10, size, &style);
        assert_eq!(scene.name, "00:00");
        assert_eq!(scene.layers[0].settings["size"], 5);
        check_frame(&scene, size, &style, &[("00:00", 0, 11)]);
    }
}
