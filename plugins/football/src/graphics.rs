use base64::{Engine, engine::general_purpose::STANDARD};
use image::{RgbaImage, imageops};
use pixel_sources::{draw_label, label_mask};
use serde_json::Value;

pub(crate) type Rgb = [u8; 3];
pub(crate) type Pixel = [u8; 4];
pub(crate) type Rect = (u32, u32, u32, u32);
pub(crate) const BLACK: Pixel = [0, 0, 0, 255];

const EDGE: u32 = 16;
const COUNT: usize = (EDGE * EDGE) as usize;

// Store one bounded, portable image in the scene. The player never needs a URL or cache.
pub fn encode(image: &RgbaImage) -> Option<String> {
    let (mut x0, mut y0) = image.dimensions();
    let (mut x1, mut y1) = (0, 0);
    for (x, y, p) in image.enumerate_pixels() {
        if p[3] != 0 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let (w, h) = (x1 - x0, y1 - y0);
    let scale = EDGE as f64 / w.max(h) as f64;
    let new_size = |d| ((d as f64 * scale).round() as u32).clamp(1, EDGE);
    let (width, height) = (new_size(w), new_size(h));
    let mut crop = imageops::crop_imm(image, x0, y0, w, h).to_image();
    for p in crop.pixels_mut() {
        let a = u16::from(p[3]);
        for v in &mut p.0[..3] {
            *v = ((u16::from(*v) * a + 127) / 255) as u8;
        }
    }
    let mut scaled = imageops::resize(&crop, width, height, imageops::FilterType::Lanczos3);
    for p in scaled.pixels_mut() {
        let a = u16::from(p[3].max(1));
        for v in &mut p.0[..3] {
            *v = ((u16::from(*v) * 255 + a / 2) / a).min(255) as u8;
        }
    }
    let mut square = RgbaImage::new(EDGE, EDGE);
    imageops::replace(
        &mut square,
        &scaled,
        ((EDGE - width) / 2).into(),
        ((EDGE - height) / 2).into(),
    );
    Some(STANDARD.encode(square.as_raw()))
}

pub(crate) struct Sprite([Pixel; COUNT]);

impl Sprite {
    pub fn decode(value: &Value) -> Option<Self> {
        let s = value.as_str()?;
        if s.len() != (COUNT * 4).div_ceil(3) * 4 {
            return None;
        }
        let bytes = STANDARD.decode(s).ok()?;
        let (rgba, rest) = bytes.as_chunks::<4>();
        if !rest.is_empty() || !rgba.iter().any(|p| p[3] > 0) {
            return None;
        }
        Some(Self(rgba.try_into().ok()?))
    }

    fn design(rows: [&str; 16], rgb: Rgb) -> Self {
        let mut sprite = Self([[0; 4]; COUNT]);
        for (row, cells) in rows.iter().zip(sprite.0.as_chunks_mut::<16>().0) {
            debug_assert_eq!(row.len(), 16);
            for (code, cell) in row.bytes().zip(cells) {
                let [r, g, b] = match code {
                    b'#' => rgb,
                    b'+' => rgb.map(|c| c / 2 + 127),
                    b'-' => rgb.map(|c| c / 2),
                    b'=' => rgb.map(|c| c / 5),
                    b'*' => [255; 3],
                    _ => continue,
                };
                *cell = [r, g, b, 255];
            }
        }
        sprite
    }

    pub fn shield(name: &str, rgb: Rgb) -> Self {
        let mut badge = Self::design(
            [
                "....###++###....",
                ".###+######+###.",
                ".#-=########=-#.",
                ".#============#.",
                "................",
                "................",
                "................",
                "................",
                "................",
                "................",
                ".#============#.",
                "..##==#**#==##..",
                "...##=#**#=##...",
                "....#+#**#+#....",
                "......####......",
                ".......++.......",
            ],
            rgb,
        );
        label(&mut badge.0, EDGE, (0, 4, EDGE, 6), name, [255; 3]);
        badge
    }

    pub fn shirt(number: &str, rgb: Rgb) -> Self {
        let mut jersey = Self::design(
            [
                "....++....++....",
                "..++##*..*##++..",
                ".+#####**#####+.",
                ".##############.",
                "###-========-###",
                "##--========--##",
                "**.-========-.**",
                "...-========-...",
                "...-========-...",
                "...-========-...",
                "...-========-...",
                "...-========-...",
                "...##########...",
                "...-########-...",
                "...----------...",
                "................",
            ],
            rgb,
        );
        digits(&mut jersey.0, EDGE, (4, 5, 8, 6), number, [255; 3]);
        jersey
    }

    pub fn draw(&self, pixels: &mut [Pixel], stride: u32, x: u32, y: u32, edge: u32) {
        for row in 0..edge {
            let from = (row * 2 + 1) * EDGE / (2 * edge) * EDGE;
            let to = (y + row) * stride + x;
            for col in 0..edge {
                let i = from + (col * 2 + 1) * EDGE / (2 * edge);
                let [r, g, b, a] = self.0[i as usize];
                let [r, g, b] =
                    [r, g, b].map(|c| ((u16::from(c) * u16::from(a) + 127) / 255) as u8);
                pixels[(to + col) as usize] = [r, g, b, 255];
            }
        }
    }
}

#[test]
fn fallback_art_keeps_transparent_corners_before_panel_compositing() {
    for sprite in [
        Sprite::shield("Feyenoord", [255, 0, 0]),
        Sprite::shirt("9", [0, 0, 255]),
    ] {
        assert_eq!(sprite.0[0][3], 0);
        assert!(sprite.0.iter().any(|pixel| pixel[3] == 255));
    }
}

pub(crate) struct Text {
    pub width: u32,
    pub height: u32,
    pub mask: Vec<u8>,
}

impl Text {
    pub fn new(value: &str) -> Self {
        Self::styled(value, "tiny5", 8)
    }

    pub fn styled(value: &str, font: &str, px: u32) -> Self {
        let (width, height, mask) = label_mask(value, font, px);
        Self {
            width,
            height,
            mask,
        }
    }

    pub fn scale(&self, (_, _, w, h): Rect) -> u32 {
        (w / self.width).min(h / self.height).max(1)
    }

    pub fn draw(&self, pixels: &mut [Pixel], stride: u32, area: Rect, tint: Rgb, offset: u32) {
        let (x, y, w, h) = area;
        let scale = self.scale(area);
        let width = w.min(self.width * scale);
        let height = h.min(self.height * scale);
        let x = x + w.saturating_sub(width) / 2;
        let y = y + h.saturating_sub(height) / 2;
        for row in 0..height {
            let start = (y + row) * stride + x;
            let first = row * self.height / height;
            let end = ((row + 1) * self.height / height).max(first + 1);
            for col in 0..width {
                let source_x = (col + offset) / scale;
                let mut alpha = 0;
                for source_y in first..end {
                    alpha = alpha.max(self.mask[(source_y * self.width + source_x) as usize]);
                }
                if alpha > 0 {
                    let [r, g, b] =
                        tint.map(|c| ((u16::from(c) * u16::from(alpha) + 127) / 255) as u8);
                    pixels[(start + col) as usize] = [r, g, b, 255];
                }
            }
        }
    }
}

pub(crate) fn label(pixels: &mut [Pixel], stride: u32, area: Rect, value: &str, tint: Rgb) {
    let text = Text::new(value);
    if text.width <= area.2 && text.height <= area.3 {
        text.draw(pixels, stride, area, tint, 0);
    } else {
        draw_label(pixels, stride, area, value, tint);
    }
}

const LARGE: [[u8; 7]; 10] = [
    [14, 27, 27, 27, 27, 27, 14],
    [4, 12, 4, 4, 4, 4, 14],
    [14, 27, 3, 6, 12, 24, 31],
    [30, 3, 3, 14, 3, 3, 30],
    [3, 7, 15, 27, 31, 3, 3],
    [31, 24, 24, 30, 3, 3, 30],
    [14, 24, 24, 30, 27, 27, 14],
    [31, 3, 6, 6, 12, 12, 12],
    [14, 27, 27, 14, 27, 27, 14],
    [14, 27, 27, 15, 3, 3, 14],
];

pub(crate) fn digits(pixels: &mut [Pixel], stride: u32, area: Rect, value: &str, tint: Rgb) {
    let (left, top, w, h) = area;
    if value.is_empty() || h == 0 || w == 0 {
        return;
    }
    let mut length = 0;
    for ch in value.bytes().take(32) {
        length += match ch {
            b'0'..=b'9' | b'+' => 6,
            b'-' => 4,
            b':' => 2,
            _ => return label(pixels, stride, area, value, tint),
        };
    }
    length -= 1;
    if h < 7 || w < length || value.len() > 32 {
        return draw_label(pixels, stride, area, value, tint);
    }
    let scale = (w / length).min(h / 7);
    let top = top + h.saturating_sub(scale * 10) / 2;
    let h = h.min(scale * 10);
    let mut x = left + (w - scale * length) / 2;
    let [r, g, b] = tint;
    for ch in value.bytes() {
        let (glyph, cols) = match ch {
            b'+' => ([0, 4, 4, 31, 4, 4, 0], 5),
            b'-' => ([0, 0, 0, 7, 0, 0, 0], 3),
            b':' => ([0, 0, 1, 0, 1, 0, 0], 1),
            _ => (LARGE[(ch - b'0') as usize], 5),
        };
        for row in 0..h {
            let bits = glyph[((row * 2 + 1) * 7 / (2 * h)) as usize];
            for col in 0..cols {
                if bits & (1 << (cols - col - 1)) != 0 {
                    let i = ((top + row) * stride + x + col * scale) as usize;
                    pixels[i..i + scale as usize].fill([r, g, b, 255]);
                }
            }
        }
        x += (cols + 1) * scale;
    }
}
