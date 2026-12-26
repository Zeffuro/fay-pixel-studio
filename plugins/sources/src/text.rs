use crate::{
    field,
    pixel_fonts::{self, Face},
};
use fontdue::Font;
use pixel_core::{Control, Descriptor, Source};
use serde_json::{Value, json};
use std::sync::LazyLock;

pub(crate) mod calendar;
mod dynamic;
mod file;
pub use file::read_text_file;
mod inline;
mod layout;
mod motion;
pub(crate) use calendar::clock_pattern;
pub(crate) use dynamic::{DEFAULT_PATTERN, register};
pub(crate) use layout::Layout;
mod style;
use inline::Inline;
use style::Style;
pub(crate) use style::{Lettering, outline_and_shadow, styled};

pub(super) static FONT: LazyLock<Font> = LazyLock::new(|| {
    Font::from_bytes(epaint_default_fonts::HACK_REGULAR, Default::default())
        .expect("bundled Hack font")
});

fn fallback_font(ch: char) -> &'static Font {
    static INTERFACE: LazyLock<[Font; 4]> = LazyLock::new(|| {
        crate::INTERFACE_FONTS.map(|(_, bytes)| {
            Font::from_bytes(bytes, Default::default()).expect("bundled interface font")
        })
    });
    if ch >= '\u{2e80}'
        && !FONT.has_glyph(ch)
        && let Some(font) = INTERFACE.iter().find(|font| font.has_glyph(ch))
    {
        return font;
    }
    &FONT
}

pub(super) static TINY5: LazyLock<Font> = LazyLock::new(|| {
    Font::from_bytes(
        include_bytes!("../fonts/Tiny5.ttf") as &[u8],
        Default::default(),
    )
    .expect("bundled Tiny5 font")
});

const DIGITS: [[u8; 5]; 12] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 2, 2, 2],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
    [0, 2, 7, 2, 0],
    [0, 0, 7, 0, 0],
];

fn pixel_label(
    pixels: &mut [[u8; 4]],
    stride: u32,
    area: (u32, u32, u32, u32),
    value: &str,
    color: [u8; 3],
) -> bool {
    let (left, top, w, h) = area;
    if h < 5 || value.is_empty() || value.len() > 64 {
        return false;
    }
    let mut width = 0;
    for ch in value.bytes() {
        width += match ch {
            b'0'..=b'9' | b'+' | b'-' => 4,
            b':' | b' ' => 2,
            _ => return false,
        };
    }
    width -= 1;
    let scale = (w / width).min(h / 5);
    if scale == 0 {
        return false;
    }
    let mut x = left + (w - width * scale) / 2;
    let y = top + (h - 5 * scale) / 2;
    let [r, g, b] = color;
    for ch in value.bytes() {
        let (glyph, columns) = match ch {
            b'0'..=b'9' => (DIGITS[(ch - b'0') as usize], 3),
            b'+' => (DIGITS[10], 3),
            b'-' => (DIGITS[11], 3),
            b':' => ([0, 1, 0, 1, 0], 1),
            _ => ([0; 5], 1),
        };
        for (row, bits) in glyph.into_iter().enumerate() {
            for col in 0..columns {
                if bits & (1 << (columns - 1 - col)) == 0 {
                    continue;
                }
                for dy in 0..scale {
                    let start = ((y + row as u32 * scale + dy) * stride + x + col * scale) as usize;
                    pixels[start..start + scale as usize].fill([r, g, b, 255]);
                }
            }
        }
        x += (columns + 1) * scale;
    }
    true
}

pub fn draw_label(
    pixels: &mut [[u8; 4]],
    stride: u32,
    area: (u32, u32, u32, u32),
    value: &str,
    color: [u8; 3],
) {
    let (x, y, w, h) = area;
    if w == 0
        || h == 0
        || x.checked_add(w).is_none_or(|right| right > stride)
        || y.checked_add(h)
            .and_then(|bottom| bottom.checked_mul(stride))
            .is_none_or(|end| end as usize > pixels.len())
    {
        return;
    }
    if !pixel_label(pixels, stride, area, value, color) {
        Strip::fit(value, w, h).center(pixels, stride, area, color);
    }
}

pub(crate) struct Strip {
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) mask: Vec<u8>,
}

pub(crate) fn system_font(settings: &Value) -> Option<std::sync::Arc<Font>> {
    settings["font"]
        .as_str()?
        .strip_prefix("system:")
        .and_then(crate::system_fonts::load)
}

fn mask_limit(px: u32) -> usize {
    300 * (2 * px.clamp(16, 256) as usize + 24).pow(2)
}

impl Strip {
    pub(crate) fn four_levels(mut self) -> Self {
        for alpha in &mut self.mask {
            *alpha = ((u16::from(*alpha) + 42) / 85 * 85) as u8;
        }
        self
    }

    pub(crate) fn fit(value: &str, width: u32, height: u32) -> Self {
        let count = value.chars().take(300).count().max(1) as u32;
        let mut size = (width.min(65535) * 5 / (3 * count))
            .min(height.min(256) * 5 / 4)
            .clamp(1, 256);
        loop {
            let run = Self::new(value, size, &FONT);
            if (run.width as u32 <= width && run.height as u32 <= height) || size == 1 {
                return run;
            }
            size -= 1;
        }
    }

    fn paint(
        &self,
        pixels: &mut [[u8; 4]],
        stride: u32,
        area: (u32, u32, u32, u32),
        origin: (i32, i32),
        color: [u8; 3],
    ) {
        self.paint_colored(pixels, stride, area, origin, |_| color);
    }

    fn paint_colored(
        &self,
        pixels: &mut [[u8; 4]],
        stride: u32,
        area: (u32, u32, u32, u32),
        origin: (i32, i32),
        tint: impl Fn(usize) -> [u8; 3],
    ) {
        let (left, top, w, h) = area;
        let (x, y) = origin;
        for row in 0.max(-y)..self.height.min(h as i32 - y) {
            let start = (top + (row + y) as u32) as usize * stride as usize + left as usize;
            for col in 0.max(-x)..self.width.min(w as i32 - x) {
                let index = (row * self.width + col) as usize;
                let alpha = self.mask[index];
                if alpha == 0 {
                    continue;
                }
                let dst = &mut pixels[start + (col + x) as usize];
                let color @ [r, g, b] = tint(index);
                if dst[3] == 0 {
                    *dst = [r, g, b, alpha];
                } else {
                    let a = u32::from(alpha);
                    let remaining = u32::from(dst[3]) * (255 - a);
                    let total = 255 * a + remaining;
                    for i in 0..3 {
                        dst[i] = ((u32::from(color[i]) * 255 * a + u32::from(dst[i]) * remaining)
                            / total) as u8;
                    }
                    dst[3] = total.div_ceil(255) as u8;
                }
            }
        }
    }

    pub(crate) fn center(
        &self,
        pixels: &mut [[u8; 4]],
        stride: u32,
        area: (u32, u32, u32, u32),
        color: [u8; 3],
    ) {
        let x = (area.2 as i32 - self.width).div_euclid(2);
        let y = (area.3 as i32 - self.height).div_euclid(2);
        self.paint(pixels, stride, area, (x, y), color);
    }
}

struct Text {
    strip: Strip,
    inline: Option<Inline>,
    size: (u32, u32),
    style: Style,
    speed: u64,
    direction: (f64, f64),
    gap: u64,
    repeat: bool,
    continuous: bool,
}

impl Text {
    fn new(settings: &Value, size: (u32, u32)) -> Self {
        Self::with_font(settings, size, system_font(settings).as_deref())
    }

    fn with_font(settings: &Value, size: (u32, u32), installed: Option<&Font>) -> Self {
        let text = settings["text"]
            .as_str()
            .unwrap_or("Hello!")
            .split_whitespace()
            .take(300)
            .flat_map(|s| s.chars().chain([' ']))
            .take(300)
            .collect::<String>();
        let size_px = settings["size"].as_u64().unwrap_or(0).min(256) as u32;
        let text = text.trim_end();
        let size_px = if size_px == 0 && Face::from_settings(settings).is_none() {
            let auto = (size.1.saturating_mul(7) / 10).max(8);
            if settings["font"] == "tiny5" {
                auto / 8 * 8
            } else {
                auto
            }
        } else {
            size_px
        };
        let lettering = Lettering::new(settings, [233, 255, 247]);
        let (mut strip, inline) = match Inline::read(settings, size.1, lettering) {
            Some((line, mut inline)) => {
                let strip = Layout::new(settings).layout(
                    &line,
                    settings,
                    size_px,
                    installed,
                    Some(&mut inline),
                );
                (strip, Some(inline))
            }
            None => (Strip::with_font(text, settings, size_px, installed), None),
        };
        let style = lettering.prepare(&mut strip);
        let moving = settings["ticker"] == true
            || (settings["scroll"] == true
                && (style.width as u32 > size.0 || style.height as u32 > size.1));
        Self {
            strip,
            inline,
            size,
            style,
            speed: if moving {
                settings["speed"].as_u64().unwrap_or(23).clamp(1, 500)
            } else {
                0
            },
            direction: motion::vector(settings["direction"].as_str()),
            gap: settings["gap"].as_u64().unwrap_or(6).min(1000),
            repeat: settings["repeat"] == true,
            continuous: settings["repeat"] == true && settings["repeat_mode"] == "continuous",
        }
    }
}

impl Source for Text {
    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        self.positions(ms, |origin| {
            self.style.paint_line(
                &self.strip,
                pixels,
                self.size,
                origin,
                self.inline.as_ref(),
                ms,
            );
        });
    }

    fn retained_bytes(&self) -> usize {
        self.strip.mask.capacity()
            + self.style.retained_bytes()
            + self.inline.as_ref().map_or(0, Inline::retained_bytes)
    }

    fn duration_ms(&self) -> Option<u64> {
        // A single pass needs a clear frame inside the playback interval.
        const CLEAR_MS: u64 = 240;
        match (self.speed, self.repeat) {
            (0, _) => None,
            (speed, true) => Some((self.period() * 1000).div_ceil(speed)),
            (speed, false) => Some((self.travel() * 1000).div_ceil(speed) + CLEAR_MS),
        }
    }

    fn animated(&self) -> bool {
        self.speed > 0 || self.inline.as_ref().is_some_and(Inline::animated)
    }

    fn holds_last_frame(&self) -> bool {
        self.speed > 0 && !self.repeat
    }
}

pub(crate) fn descriptor() -> Descriptor {
    styled(Descriptor {
        id: "text",
        title: "sources-text",
        defaults: json!({
            "text": "Hello!",
            "font": "hack",
            "color": [233, 255, 247],
            "size": 0,
            "scroll": false,
            "ticker": false,
            "speed": 23,
            "direction": "left",
            "gap": 6,
            "repeat": true,
            "repeat_mode": "exit",
            "input": "literal",
            "path": ""
        }),
        fields: vec![
            field(
                "input",
                "text-input",
                Control::Choice(&[
                    ("literal", "text-literal"),
                    ("template", "text-template"),
                    ("file", "text-file"),
                ]),
            ),
            field("text", "sources-field-text", Control::Text),
            field("path", "text-file", Control::File),
            pixel_fonts::font_field(),
            field("color", "sources-foreground", Control::Color),
            field("size", "sources-size", Control::Number(0, 256)),
            field("scroll", "sources-scroll-long-text", Control::Toggle),
            field("ticker", "sources-always-scroll", Control::Toggle),
            field(
                "direction",
                "sources-direction",
                Control::Choice(motion::DIRECTIONS),
            ),
            field("speed", "sources-speed", Control::Number(1, 500)),
            field("repeat", "sources-repeat", Control::Toggle),
            field(
                "repeat_mode",
                "text-repeat-mode",
                Control::Choice(&[("exit", "text-exit"), ("continuous", "text-continuous")]),
            ),
            field("gap", "sources-gap", Control::Number(0, 1000)),
        ],
        prepare: |settings, size| {
            pixel_core::validate_size(size)?;
            Ok(Box::new(Text::new(settings, size)))
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accented_tiny5_is_binary_at_eight_pixels() {
        let render = |text| {
            let settings = json!({
                "font": "tiny5",
                "text": text,
                "size": 8,
                "color": [255, 255, 255]
            });
            let mut pixels = [[0, 0, 0, 255]; 32 * 8];
            Text::new(&settings, (32, 8)).paint(0, &mut pixels);
            pixels
        };
        let accented = render("Één");
        assert_ne!(accented, render("Een"));
        assert!(accented.contains(&[255; 4]));
        assert!(accented.contains(&[0, 0, 0, 255]));
        assert!(
            accented
                .iter()
                .all(|&p| p == [0, 0, 0, 255] || p == [255; 4])
        );
    }

    #[test]
    fn tiny5_auto_size_uses_the_pixel_grid_and_manual_sizes_are_exact() {
        let mut settings = json!({"font": "tiny5", "text": "FAY"});
        for (height, expected) in [(7, 8), (16, 8), (32, 16), (64, 40)] {
            let auto = Text::new(&settings, (64, height));
            let reference = Strip::new("FAY", expected, &TINY5);
            assert_eq!(auto.strip.mask, reference.mask);
            assert_eq!(auto.strip.height, (expected * 5 / 8) as i32);
        }
        settings["size"] = json!(13);
        let manual = Text::new(&settings, (64, 16));
        assert_eq!(manual.strip.mask, Strip::new("FAY", 13, &TINY5).mask);
        assert!(manual.strip.mask.iter().any(|a| (1..255).contains(a)));
        assert!(crate::TINY5_LICENSE.contains("The Tiny5 Project Authors"));
    }

    #[test]
    fn tiny5_uses_hack_metrics_and_coverage_for_missing_characters() {
        let ch = ('!'..='\u{ffff}')
            .find(|&c| FONT.has_glyph(c) && !TINY5.has_glyph(c) && FONT.metrics(c, 8.0).width > 0)
            .unwrap();
        let text = ch.to_string();
        let tiny = Strip::new(&text, 8, &TINY5);
        let hack = Strip::new(&text, 8, &FONT);
        assert_eq!((tiny.width, tiny.height), (hack.width, hack.height));
        assert_eq!(tiny.mask, hack.mask);
    }

    #[test]
    fn ticker_forces_motion_in_both_directions_even_when_short() {
        let settings = json!({
            "text": "A",
            "ticker": true,
            "speed": 10,
            "repeat": true,
            "gap": 6
        });
        let mut text = Text::new(&settings, (32, 16));
        let mut pixels = vec![[0; 4]; 512];
        assert_eq!(text.position(1000).0, 22);
        text.paint(1000, &mut pixels);
        assert!(pixels.iter().any(|p| p[3] > 0));
        assert!(
            pixels
                .iter()
                .enumerate()
                .all(|(i, p)| p[3] == 0 || i % 32 >= 22)
        );
        let cycle = text.duration_ms().unwrap();
        assert_eq!(text.position(cycle - 100).0, -text.strip.width - 5);
        assert_eq!(text.position(cycle).0, 32);
        text.direction = motion::vector(Some("right"));
        assert_eq!(text.position(1000).0, 10 - text.strip.width);
        assert_eq!(text.position(cycle).0, -text.strip.width);
    }

    #[test]
    fn single_pass_ticker_never_returns_after_the_last_pixel() {
        for direction in ["left", "right"] {
            let text = Text::new(
                &json!({
                    "text": "Hello",
                    "ticker": true,
                    "direction": direction,
                    "repeat": false
                }),
                (32, 16),
            );
            let end = text.duration_ms().unwrap();
            for ms in [end, 2 * end, u64::MAX] {
                let mut pixels = vec![[0; 4]; 512];
                text.paint(ms, &mut pixels);
                assert!(pixels.iter().all(|p| *p == [0; 4]));
            }
        }
    }

    #[test]
    fn long_scroll_crosses_the_panel_and_holds_a_transparent_tail() {
        for (w, h) in [(64, 16), (32, 32), (16, 64)] {
            for direction in ["left", "right"] {
                let settings = json!({
                    "text": "FAY PIXEL STUDIO", "scroll": true, "speed": 23,
                    "direction": direction, "repeat": false, "gap": 1000
                });
                let text = Text::new(&settings, (w, h));
                assert!(text.strip.width > w as i32);
                let travel = u64::from(w) + text.strip.width as u64;
                let exit_ms = (travel * 1000).div_ceil(23);
                assert_eq!(text.duration_ms(), Some(exit_ms + 240));

                let mut pixels = vec![[0; 4]; (w * h) as usize];
                let mut previous = pixels.clone();
                let mut ink = 0;
                for step in 0..=travel {
                    pixels.fill([0; 4]);
                    text.paint((step * 1000).div_ceil(23), &mut pixels);
                    if step == 0 || step == travel {
                        assert!(pixels.iter().all(|p| *p == [0; 4]));
                    }
                    for (row, old) in pixels
                        .chunks_exact(w as usize)
                        .zip(previous.chunks_exact(w as usize))
                    {
                        let last = row.len() - 1;
                        if direction == "right" {
                            assert_eq!(row[1..], old[..last]);
                        } else {
                            assert_eq!(row[..last], old[1..]);
                        }
                    }
                    ink += pixels.iter().filter(|p| p[3] != 0).count();
                    std::mem::swap(&mut pixels, &mut previous);
                }
                let strip_ink = text.strip.mask.iter().filter(|&&alpha| alpha != 0).count();
                assert!(strip_ink > 0);
                assert_eq!(ink, strip_ink * w as usize);
                for ms in [exit_ms, exit_ms + 239] {
                    pixels.fill([0; 4]);
                    text.paint(ms, &mut pixels);
                    assert!(pixels.iter().all(|p| *p == [0; 4]));
                }
            }
        }
    }

    #[test]
    fn terminal_frames_reveal_the_underlying_scene_at_layer_tempo() {
        use pixel_core::{Canvas, Layer, Registry, Scene};

        let mut registry = Registry::default();
        crate::register(&mut registry).unwrap();
        let size = (64, 16);
        let settings = json!({
            "text": "A",
            "ticker": true,
            "speed": 10,
            "direction": "right"
        });
        let text = Text::new(&settings, size);
        let mut ticker = Layer::new("text", settings);
        ticker.tempo = 200;
        let background = [20, 40, 60];
        let scene = Scene {
            name: "Ticker".into(),
            layers: vec![Layer::new("solid", json!({"color": background})), ticker],
        }
        .prepare(&registry, size)
        .unwrap();
        let mut canvas = Canvas::default();
        let duration = scene.suggested_duration_ms().unwrap();
        assert_eq!(duration, text.duration_ms().unwrap().div_ceil(2));
        let mut clear_ms = 0;
        for ms in (0..duration).step_by(50) {
            scene.render(ms, &mut canvas);
            let clear = canvas.rgb.iter().all(|&rgb| rgb == background);
            if ms == 0 {
                assert!(clear);
            }
            if ms == 1000 {
                assert!(!clear);
            }
            clear_ms = if clear {
                clear_ms + (duration - ms).min(50)
            } else {
                0
            };
        }
        assert!(clear_ms >= 100);
    }

    #[test]
    fn manual_font_size_changes_rendered_letters_on_square_panels() {
        let render = |size| {
            let text = Text::new(&json!({"text": "FA", "size": size}), (32, 32));
            let mut pixels = vec![[0; 4]; 1024];
            text.paint(0, &mut pixels);
            assert!(pixels.iter().any(|p| p[3] > 0));
            pixels
        };
        assert_ne!(render(8), render(20));
    }

    #[test]
    fn size_and_color_affect_ink_while_transparent_margins_and_overflow_scroll_survive() {
        let mut settings = json!({
            "text": "FAY",
            "scroll": true,
            "size": 8,
            "color": [12, 34, 56]
        });
        let small = Text::new(&settings, (32, 16));
        assert!(!small.animated());
        let mut pixels = vec![[0; 4]; 512];
        small.paint(123, &mut pixels);
        assert!(
            pixels
                .iter()
                .any(|p| p[..3] == [12, 34, 56] && p[3] > 0 && p[3] < 255)
        );
        assert_eq!(pixels[0], [0; 4]);
        settings["size"] = json!(26);
        let large = Text::new(&settings, (32, 16));
        assert!(large.animated());
        assert!(large.strip.height > small.strip.height);
        settings["text"] = json!("");
        let empty = Text::new(&settings, (32, 16));
        pixels.fill([0; 4]);
        empty.paint(0, &mut pixels);
        assert!(pixels.iter().all(|p| *p == [0; 4]));
    }
}
