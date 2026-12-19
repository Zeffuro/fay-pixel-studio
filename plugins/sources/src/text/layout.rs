use super::{FONT, Face, Inline, Strip, TINY5, mask_limit, system_font};
use fontdue::Font;
use serde_json::Value;

#[derive(Clone, Copy, Default)]
pub(crate) struct Layout {
    pub(crate) spacing: i32,
    pub(crate) mono: bool,
    pub(crate) hide_colons: bool,
}

impl Layout {
    pub(crate) fn new(settings: &Value) -> Self {
        Self {
            spacing: settings["letter_spacing"]
                .as_i64()
                .unwrap_or(0)
                .clamp(-8, 32) as i32,
            mono: settings["monospace"] == true,
            hide_colons: false,
        }
    }

    pub(crate) fn strip(
        self,
        text: &str,
        settings: &Value,
        size_px: u32,
        installed: Option<&Font>,
    ) -> Strip {
        self.layout(text, settings, size_px, installed, None)
    }

    pub(super) fn layout(
        self,
        text: &str,
        settings: &Value,
        size_px: u32,
        installed: Option<&Font>,
        inline: Option<&mut Inline>,
    ) -> Strip {
        match Face::from_settings(settings) {
            Some(face) => Strip::bitmap(text, face, size_px, self, inline),
            None if settings["font"] == "tiny5" => self.outline_font(text, size_px, &TINY5, inline),
            None => self.outline_font(text, size_px, installed.unwrap_or(&FONT), inline),
        }
    }
}

impl Strip {
    pub(crate) fn for_font(text: &str, settings: &Value, size_px: u32) -> Self {
        Self::with_font(text, settings, size_px, system_font(settings).as_deref())
    }

    pub(super) fn with_font(
        text: &str,
        settings: &Value,
        size_px: u32,
        installed: Option<&Font>,
    ) -> Self {
        Layout::new(settings).strip(text, settings, size_px, installed)
    }

    pub(super) fn new(text: &str, size: u32, primary: &Font) -> Self {
        Layout::default().outline_font(text, size, primary, None)
    }
}

impl Layout {
    fn outline_font(
        self,
        text: &str,
        size: u32,
        primary: &Font,
        mut inline: Option<&mut Inline>,
    ) -> Strip {
        let px = size.clamp(1, 256) as f32;
        let mut pen = 0.0f32;
        let mut left = 0;
        let mut right = 0;
        let mut top = i32::MAX;
        let mut bottom = i32::MIN;
        let mut glyphs = Vec::new();
        let metrics = |ch| {
            let mut font = if primary.has_glyph(ch) {
                primary
            } else {
                super::fallback_font(ch)
            };
            let mut m = font.metrics(ch, px);
            if m.width > 1024
                || m.height > 1024
                || m.xmin.unsigned_abs() > 1024
                || m.ymin.unsigned_abs() > 1024
                || !(0.0..=1024.0).contains(&m.advance_width)
            {
                font = &FONT;
                m = font.metrics(ch, px);
            }
            (font, m)
        };
        let cell = self.mono.then(|| {
            text.chars()
                .take(300)
                .chain(' '..='~')
                .map(|ch| {
                    let (_, m) = metrics(ch);
                    (m.width as i32).max(m.advance_width.ceil() as i32)
                })
                .max()
                .unwrap_or(1)
        });
        for (index, ch) in text.chars().take(300).enumerate() {
            if let Some(edge) = inline
                .as_mut()
                .and_then(|line| line.place_icon(index, pen.round() as i32))
            {
                right = right.max(pen.round() as i32 + edge);
                pen += (edge + self.spacing).max(1) as f32;
                continue;
            }
            let (font, m) = metrics(ch);
            let offset = cell.map_or(m.xmin, |w| (w - m.width as i32) / 2);
            let x = pen.round() as i32 + offset;
            let y = -m.ymin - m.height as i32;
            let advance = cell.map_or(m.advance_width, |w| w as f32);
            let step = (advance + self.spacing as f32).max(advance.min(1.));
            let end = pen + advance;
            pen += step;
            left = left.min(x);
            right = right.max(x + m.width as i32).max(end.round() as i32);
            if m.height > 0 {
                top = top.min(y);
                bottom = bottom.max(-m.ymin);
                if !self.hide_colons || ch != ':' {
                    glyphs.push((font, ch, x, y, index));
                }
            }
        }
        let width = (right - left).max(1);
        let ink = bottom.saturating_sub(top).max(1);
        let height = ink.max(inline.as_ref().map_or(0, |line| line.edge));
        top -= (height - ink) / 2;
        if (width as usize + 22)
            .checked_mul(height as usize + 22)
            .is_none_or(|n| n > mask_limit(size))
        {
            if !std::ptr::eq(primary, &*FONT) {
                return self.outline_font(text, size, &FONT, inline);
            }
            return Strip {
                width: 1,
                height: 1,
                mask: vec![0],
            };
        }
        let mut mask = vec![0u8; (width * height) as usize];
        if let Some(line) = &mut inline {
            line.allocate(left, mask.len());
        }
        for (font, ch, x, y, index) in glyphs {
            let (m, alpha) = font.rasterize(ch, px);
            for row in 0..m.height {
                let offset = (y - top + row as i32) * width + x - left;
                for col in 0..m.width {
                    let pixel = offset as usize + col;
                    let a = alpha[row * m.width + col];
                    if a > mask[pixel] {
                        mask[pixel] = a;
                        if let Some(line) = &mut inline {
                            line.tint(index, pixel);
                        }
                    }
                }
            }
        }
        Strip {
            width,
            height,
            mask,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{Text, descriptor};
    use pixel_core::Source;
    use serde_json::json;

    #[test]
    fn spacing_changes_only_the_gaps_and_counts_toward_scroll_travel() {
        let mut settings = descriptor().defaults;
        settings["text"] = json!("FFF");
        settings["scroll"] = true.into();
        settings["size"] = json!(10);
        settings["font"] = json!("tiny");
        let size = (24, 16);
        let tight = Text::new(&settings, size);
        assert_eq!(tight.strip.width, 22);
        assert!(!tight.animated());
        settings["letter_spacing"] = 2.into();
        let spaced = Text::new(&settings, size);
        assert_eq!(spaced.strip.width, 26);
        assert!(spaced.animated() && spaced.repeat);
        assert_eq!(
            spaced.position(spaced.duration_ms().unwrap()),
            spaced.position(0)
        );
        let rows = tight.strip.mask.as_chunks::<22>().0;
        let wider_rows = spaced.strip.mask.as_chunks::<26>().0;
        for (original, wider) in rows.iter().zip(wider_rows) {
            for i in 0..3 {
                assert_eq!(original[8 * i..8 * i + 6], wider[10 * i..10 * i + 6]);
            }
        }
        settings["letter_spacing"] = (-2).into();
        settings.as_object_mut().unwrap().remove("repeat");
        let old = Text::new(&settings, size);
        assert_eq!(old.strip.width, 18);
        assert!(!old.repeat);
    }

    #[test]
    fn monospace_centers_proportional_glyphs_on_equal_advances() {
        let mut cfg = json!({"font": "tiny5", "size": 16, "letter_spacing": 2});
        let strip = |text: &str, settings: &Value| Strip::for_font(text, settings, 16);
        assert!(strip("ii", &cfg).width < strip("WW", &cfg).width);
        let pair = strip("iW", &cfg);
        assert_eq!(
            pair.width,
            strip("i", &cfg).width + strip("W", &cfg).width + 2
        );
        cfg["monospace"] = true.into();
        assert_eq!(strip("ii", &cfg).width, strip("WW", &cfg).width);
        let left = strip("iW", &cfg);
        let right = strip("Wi", &cfg);
        assert_eq!(left.width, right.width);
        assert!(left.width > pair.width);
        let width = left.width as usize;
        let cell = (width - 2) / 2;
        for (l, r) in left
            .mask
            .chunks_exact(width)
            .zip(right.mask.chunks_exact(width))
        {
            assert_eq!(l[..cell], r[cell + 2..]);
            assert_eq!(l[cell + 2..], r[..cell]);
            assert_eq!(l[cell..cell + 2], [0, 0]);
        }
    }

    #[test]
    fn fractional_bitmap_scaling_keeps_pixel_spacing_exact() {
        for font in ["tiny", "medium", "arcade"] {
            for size in [8, 11, 16, 23] {
                let width = |spacing| {
                    Strip::for_font(
                        "TEST",
                        &json!({"font": font, "letter_spacing": spacing}),
                        size,
                    )
                    .width
                };
                assert_eq!(width(2), width(0) + 6, "{font} at {size}");
                assert_eq!(width(-1), width(0) - 3, "{font} at {size}");
            }
        }
    }
}
