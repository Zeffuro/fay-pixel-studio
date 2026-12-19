use super::{Face, Inline, Layout, Strip};
use crate::{color, field};
use image::{
    GrayImage,
    imageops::{FilterType, resize},
};
use pixel_core::{Control, Descriptor};
use serde_json::{Value, json};

pub(crate) fn styled(mut descriptor: Descriptor) -> Descriptor {
    let defaults = json!({
        "letter_spacing": 0, "monospace": false,
        "edges": "smooth", "opacity": 100
    });
    descriptor
        .defaults
        .as_object_mut()
        .unwrap()
        .extend(defaults.as_object().unwrap().clone());
    descriptor.fields.extend([
        field(
            "letter_spacing",
            "sources-letter-spacing",
            Control::Number(-8, 32),
        ),
        field("monospace", "sources-monospace", Control::Toggle),
        field(
            "edges",
            "sources-edges",
            Control::Choice(&[
                ("smooth", "sources-edges-smooth"),
                ("crisp", "sources-edges-crisp"),
                ("dither", "sources-edges-dither"),
            ]),
        ),
        field("opacity", "sources-opacity", Control::Number(0, 100)),
    ]);
    outline_and_shadow(descriptor)
}

pub(crate) fn outline_and_shadow(mut descriptor: Descriptor) -> Descriptor {
    let defaults = json!({
        "outline": 0, "outline_color": [0, 0, 0],
        "shadow": false, "shadow_color": [25, 32, 55], "shadow_size": 0, "shadow_x": 1, "shadow_y": 1
    });
    descriptor
        .defaults
        .as_object_mut()
        .unwrap()
        .extend(defaults.as_object().unwrap().clone());
    descriptor.fields.extend([
        field("outline", "sources-outline", Control::Number(0, 3)),
        field("outline_color", "sources-outline-color", Control::Color),
        field("shadow", "sources-shadow", Control::Toggle),
        field("shadow_color", "sources-shadow-color", Control::Color),
        field("shadow_size", "sources-shadow-size", Control::Number(0, 8)),
        field("shadow_x", "sources-shadow-x", Control::Number(-8, 8)),
        field("shadow_y", "sources-shadow-y", Control::Number(-8, 8)),
    ]);
    descriptor
}

impl Strip {
    pub(super) fn bitmap(
        text: &str,
        face: Face,
        size: u32,
        layout: Layout,
        mut inline: Option<&mut Inline>,
    ) -> Self {
        let (w, h) = face.dimensions();
        let left = (8 - w) / 2;
        let top = (16 - h) / 2;
        let mut first = top;
        let mut last = top + h;
        let mut glyphs = Vec::new();
        for ch in text.chars().take(300) {
            let ch = if layout.hide_colons && ch == ':' {
                ' '
            } else {
                ch
            };
            let cell = face.cell(ch).unwrap_or_else(|| fallback(ch, w, h));
            if let Some(y) = cell.iter().position(|&bits| bits != 0) {
                first = first.min(y);
                last = last.max(cell.iter().rposition(|&bits| bits != 0).unwrap() + 1);
            }
            glyphs.push(cell);
        }
        let width = ((w + 1) * glyphs.len()).saturating_sub(1).max(1);
        let height = last - first;
        let mut mask = vec![0; width * height];
        for (index, cell) in glyphs.iter().enumerate() {
            for (row, &bits) in cell[first..last].iter().enumerate() {
                let x = row * width + index * (w + 1);
                for col in 0..w {
                    if bits & (1 << (left + col)) != 0 {
                        mask[x + col] = 255;
                    }
                }
            }
        }
        let size = if size == 0 { h as u32 } else { size };
        let image = GrayImage::from_raw(width as u32, height as u32, mask).unwrap();
        let scale = |n: usize| ((n as u32 * size + h as u32 / 2) / h as u32).max(1);
        let filter = if size.is_multiple_of(h as u32) {
            FilterType::Nearest
        } else {
            FilterType::Triangle
        };
        let edge = inline.as_ref().map_or(0, |line| line.edge);
        if edge > 0
            || (glyphs.len() > 1
                && (layout.spacing != 0 || (layout.mono && !size.is_multiple_of(h as u32))))
        {
            let slot = |index: usize| {
                if layout.mono {
                    let cell = scale(w) as usize;
                    let step = (cell as i32 + scale(1) as i32 + layout.spacing).max(1) as usize;
                    return (index * step, cell);
                }
                let step = ((w + 1) as i32 * size as i32 + h as i32 * layout.spacing).max(h as i32);
                let origin = index * step as usize + h / 2;
                let x = origin / h;
                (x, ((origin + w * size as usize) / h - x).max(1))
            };
            let mut slots = Vec::new();
            let mut width = 0;
            let mut shift = 0;
            for index in 0..glyphs.len() {
                let (base, cell) = slot(index);
                let x = base as i32 + shift;
                if let Some(side) = inline.as_mut().and_then(|line| line.place_icon(index, x)) {
                    shift = x + (side + scale(1) as i32 + layout.spacing).max(1)
                        - slot(index + 1).0 as i32;
                    width = width.max((x + side) as usize);
                } else {
                    slots.push((index, x as usize, cell));
                    width = width.max(x as usize + cell);
                }
            }
            let ink = if slots.is_empty() {
                0
            } else {
                scale(height) as usize
            };
            let height = ink.max(edge as usize);
            let mut mask = vec![0u8; width * height];
            if let Some(line) = &mut inline {
                line.allocate(0, mask.len());
            }
            for (index, x, cell) in slots {
                let area = image::imageops::crop_imm(
                    &image,
                    (index * (w + 1)) as u32,
                    0,
                    w as u32,
                    image.height(),
                );
                let glyph = resize(&*area, cell as u32, ink as u32, filter);
                for (row, src) in glyph.as_raw().chunks_exact(cell).enumerate() {
                    let offset = (row + (height - ink) / 2) * width + x;
                    for (col, &alpha) in src.iter().enumerate() {
                        if alpha > mask[offset + col] {
                            mask[offset + col] = alpha;
                            if let Some(line) = &mut inline {
                                line.tint(index, offset + col);
                            }
                        }
                    }
                }
            }
            return Self {
                width: width as i32,
                height: height as i32,
                mask,
            };
        }
        let scaled = if size == h as u32 {
            image
        } else {
            resize(&image, scale(width), scale(height), filter)
        };
        if let Some(line) = inline {
            line.allocate(0, scaled.as_raw().len());
            let stride = scaled.width() as usize;
            for x in 0..stride {
                let index = ((2 * x + 1) * width + stride) / (2 * stride * (w + 1));
                for row in 0..scaled.height() as usize {
                    line.tint(index, row * stride + x);
                }
            }
        }
        Self {
            width: scaled.width() as i32,
            height: scaled.height() as i32,
            mask: scaled.into_raw(),
        }
    }

    fn expanded(&self, radius: i32) -> Self {
        let width = self.width + 2 * radius;
        let height = self.height + 2 * radius;
        let mut mask = vec![0u8; (width * height) as usize];
        // Two one-dimensional max filters give the square stroke around each lit pixel.
        for (row, src) in self.mask.chunks_exact(self.width as usize).enumerate() {
            let start = row * width as usize;
            for (x, &alpha) in src.iter().enumerate() {
                if alpha != 0 {
                    for dst in &mut mask[start + x..=start + x + 2 * radius as usize] {
                        *dst = (*dst).max(alpha);
                    }
                }
            }
        }
        for y in (1..height).rev() {
            let (before, current) = mask.split_at_mut((y * width) as usize);
            for row in before
                .chunks_exact(width as usize)
                .rev()
                .take(2 * radius as usize)
            {
                for (dst, &src) in current.iter_mut().zip(row) {
                    *dst = (*dst).max(src);
                }
            }
        }
        Self {
            width,
            height,
            mask,
        }
    }
}

fn fallback(ch: char, width: usize, height: usize) -> [u8; 16] {
    let (metrics, coverage) = super::fallback_font(ch).rasterize(ch, 16.0);
    let mut cell = [0; 16];
    if coverage.is_empty() {
        return cell;
    }
    let source =
        GrayImage::from_raw(metrics.width as u32, metrics.height as u32, coverage).unwrap();
    let glyph = resize(&source, width as u32, height as u32, FilterType::Triangle);
    for (x, y, alpha) in glyph.enumerate_pixels() {
        if alpha[0] >= 80 {
            cell[(16 - height) / 2 + y as usize] |= 1 << ((8 - width) / 2 + x as usize);
        }
    }
    cell
}

pub(crate) struct Style {
    pub(crate) width: i32,
    pub(crate) height: i32,
    outline: Option<Strip>,
    spread_mask: Option<Strip>,
    lettering: Lettering,
}

#[derive(Clone, Copy)]
pub(crate) struct Lettering {
    pub(super) color: [u8; 3],
    radius: i32,
    spread: i32,
    outline_color: [u8; 3],
    shadow: Option<[u8; 3]>,
    dx: i32,
    dy: i32,
    opacity: u32,
    dither: bool,
    crisp: bool,
}

impl Lettering {
    pub(crate) fn new(settings: &Value, fallback: [u8; 3]) -> Self {
        let radius = settings["outline"].as_u64().unwrap_or(0).min(3) as i32;
        let shadow =
            (settings["shadow"] == true).then(|| color(&settings["shadow_color"], [25, 32, 55]));
        let offset = |key: &str| {
            if shadow.is_some() {
                settings[key].as_i64().unwrap_or(1).clamp(-8, 8) as i32
            } else {
                0
            }
        };
        let spread = if shadow.is_some() {
            settings["shadow_size"].as_u64().unwrap_or(0).min(8) as i32
        } else {
            0
        };
        Self {
            color: color(&settings["color"], fallback),
            radius,
            spread,
            outline_color: color(&settings["outline_color"], [0; 3]),
            shadow,
            dx: offset("shadow_x") - spread,
            dy: offset("shadow_y") - spread,
            opacity: settings["opacity"].as_u64().unwrap_or(100).min(100) as u32,
            dither: settings["edges"] == "dither",
            crisp: settings["edges"] == "crisp",
        }
    }

    pub(crate) fn padding(&self) -> [(i32, i32); 2] {
        [self.dx, self.dy].map(|delta| {
            (
                self.radius - delta.min(0),
                self.radius + (delta + 2 * self.spread).max(0),
            )
        })
    }

    pub(crate) fn prepare(self, strip: &mut Strip) -> Style {
        if self.crisp {
            for alpha in &mut strip.mask {
                *alpha = if *alpha >= 128 { 255 } else { 0 };
            }
        }
        let outline = (self.radius > 0).then(|| strip.expanded(self.radius));
        let silhouette = outline.as_ref().unwrap_or(strip);
        let spread_mask = (self.spread > 0).then(|| silhouette.expanded(self.spread));
        let [(left, right), (top, bottom)] = self.padding();
        Style {
            width: strip.width + left + right,
            height: strip.height + top + bottom,
            outline,
            spread_mask,
            lettering: self,
        }
    }
}

impl Style {
    pub(super) fn retained_bytes(&self) -> usize {
        self.outline
            .iter()
            .chain(&self.spread_mask)
            .map(|strip| strip.mask.capacity())
            .sum()
    }

    pub(crate) fn paint(
        &self,
        strip: &Strip,
        pixels: &mut [[u8; 4]],
        size: (u32, u32),
        origin: (i32, i32),
    ) {
        self.paint_line(strip, pixels, size, origin, None, 0)
    }

    pub(super) fn paint_line(
        &self,
        strip: &Strip,
        pixels: &mut [[u8; 4]],
        (w, h): (u32, u32),
        (left, top): (i32, i32),
        inline: Option<&Inline>,
        ms: u64,
    ) {
        let ink = self.lettering;
        if ink.opacity == 0 {
            return;
        }
        let radius = ink.radius;
        let height = self.height;
        let x = left - ink.dx.min(0);
        let y = top - ink.dy.min(0);
        let area = (0, 0, w, h);
        for pass in [Pass::Shadow, Pass::Outline, Pass::Fill] {
            if matches!(pass, Pass::Shadow) && ink.shadow.is_none()
                || matches!(pass, Pass::Outline) && radius == 0
            {
                continue;
            }
            let mut draw =
                |style: &Style, mask: &Strip, colors: &[[u8; 3]], (x, y): (i32, i32)| match pass {
                    Pass::Shadow => {
                        let spread = style
                            .spread_mask
                            .as_ref()
                            .or(style.outline.as_ref())
                            .unwrap_or(mask);
                        spread.paint(
                            pixels,
                            w,
                            area,
                            (x + ink.dx, y + ink.dy),
                            ink.shadow.unwrap(),
                        );
                    }
                    Pass::Outline => {
                        style.outline.as_ref().unwrap().paint(
                            pixels,
                            w,
                            area,
                            (x, y),
                            ink.outline_color,
                        );
                    }
                    Pass::Fill => {
                        mask.paint_colored(pixels, w, area, (x + radius, y + radius), |index| {
                            colors.get(index).copied().unwrap_or(ink.color)
                        })
                    }
                };
            draw(
                self,
                strip,
                inline.map_or(&[], |line| line.colors.as_slice()),
                (x, y),
            );
            if let Some(line) = inline {
                for (offset, frame) in line.frames(ms) {
                    let top = y + (strip.height - frame.strip.height) / 2;
                    draw(&frame.style, &frame.strip, &frame.colors, (x + offset, top));
                }
            }
        }
        if ink.opacity == 100 && !ink.dither {
            return;
        }

        const BAYER: [[u32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
        for row in top.max(0)..(top + height).min(h as i32) {
            for col in left.max(0)..(left + self.width).min(w as i32) {
                let pixel = &mut pixels[(row as u32 * w + col as u32) as usize];
                let alpha = (u32::from(pixel[3]) * ink.opacity + 50) / 100;
                let threshold = BAYER[(row - y - radius).rem_euclid(4) as usize]
                    [(col - x - radius).rem_euclid(4) as usize];
                pixel[3] = if !ink.dither {
                    alpha as u8
                } else if alpha * 32 > (threshold * 2 + 1) * 255 {
                    255
                } else {
                    0
                };
                if pixel[3] == 0 {
                    *pixel = [0; 4];
                }
            }
        }
    }
}

enum Pass {
    Shadow,
    Outline,
    Fill,
}

#[cfg(test)]
mod tests {
    use super::super::{Text, descriptor};
    use crate::panel_text;
    use pixel_core::Source;
    use serde_json::json;
    use std::collections::HashSet;

    fn frame(source: &dyn Source, size: (u32, u32), ms: u64) -> Vec<[u8; 4]> {
        let mut pixels = vec![[0; 4]; (size.0 * size.1) as usize];
        source.paint(ms, &mut pixels);
        pixels
    }

    #[test]
    fn native_and_rendered_letters_use_the_same_unmirrored_bitmaps() {
        for (font, width, height) in [("tiny", 3, 5), ("medium", 5, 7), ("arcade", 7, 12)] {
            let size = (8, 16);
            let mut settings = panel_text::descriptor().defaults;
            settings["font"] = json!(font);
            settings["effect"] = json!("fixed");
            let mut seen = HashSet::new();
            for ch in ' '..='~' {
                settings["text"] = json!(format!("F{ch}"));
                let native = panel_text::prepare(&settings, (16, 16)).unwrap();
                let cell = panel_text::plain_glyphs(native.native_text().unwrap())[1];
                assert_eq!(cell == [0; 16], ch == ' ', "{font} {ch}");
                if ch.is_ascii_uppercase() || ch.is_ascii_digit() {
                    assert!(seen.insert(cell), "{font} {ch}");
                }
                if ch == 'F' {
                    let bottom = cell[(16 - height) / 2 + height - 1];
                    assert_ne!(bottom & 0x0f, 0);
                    assert_eq!(bottom & 0xf0, 0);
                }
                settings["text"] = json!(ch);
                let text = Text::new(&settings, size);
                let pixels = frame(&text, size, 0);
                if ch != ' ' {
                    assert_eq!(text.strip.width, width);
                    assert_eq!(text.strip.height, height as i32);
                }
                for (i, pixel) in pixels.iter().enumerate() {
                    assert_eq!(
                        pixel[3] != 0,
                        cell[i / 8] & (1 << (i % 8)) != 0,
                        "{font} {ch} {i}"
                    );
                }
            }
        }
    }

    #[test]
    fn accents_share_a_baseline_and_unmapped_native_glyphs_use_hack_checks() {
        for font in ["tiny", "medium", "arcade"] {
            let mut settings = panel_text::descriptor().defaults;
            settings["font"] = json!(font);
            settings["text"] = json!("AÁËÇë€");
            let panel = panel_text::prepare(&settings, (64, 16)).unwrap();
            let cells = &panel_text::plain_glyphs(panel.native_text().unwrap());
            let bounds = |i: usize| {
                let cell = &cells[i];
                (
                    cell.iter().position(|&b| b != 0).unwrap(),
                    cell.iter().rposition(|&b| b != 0).unwrap(),
                )
            };
            assert!(bounds(1).0 < bounds(0).0);
            assert_eq!(bounds(1).1, bounds(0).1);
            assert!(bounds(3).1 > bounds(0).1);
            assert_ne!(cells[5], [0; 16]);
            settings["text"] = json!("AÁËÇë");
            let text = Text::new(&settings, (64, 16));
            let ink = frame(&text, (64, 16), 0)
                .iter()
                .filter(|p| p[3] != 0)
                .count();
            let native_ink: u32 = cells[..5].iter().flatten().map(|b| b.count_ones()).sum();
            assert_eq!(ink as u32, native_ink);
            settings["text"] = json!("€");
            let euro = Text::new(&settings, (8, 16));
            assert!(frame(&euro, (8, 16), 0).iter().any(|p| p[3] > 0));
            settings["text"] = json!("\u{10ffff}");
            assert!(panel_text::prepare(&settings, (64, 16)).is_err());
        }
    }

    #[test]
    fn omitted_fields_keep_hack_and_explicit_sizes_resample_pixel_faces() {
        let size = (64, 16);
        let old = Text::new(&json!({"text": "FAY"}), size);
        let mut defaults = descriptor().defaults;
        defaults["text"] = json!("FAY");
        let new = Text::new(&defaults, size);
        assert_eq!(frame(&old, size, 0), frame(&new, size, 0));
        for font in ["hack", "tiny", "medium", "arcade"] {
            let mut settings = json!({"font": font, "text": "FAY", "size": 11});
            let smooth = frame(&Text::new(&settings, size), size, 0);
            assert!(smooth.iter().any(|p| (1..255).contains(&p[3])));
            settings["edges"] = json!("crisp");
            let crisp = frame(&Text::new(&settings, size), size, 0);
            for (p, q) in smooth.iter().zip(&crisp) {
                assert_eq!(q[3], if p[3] >= 128 { 255 } else { 0 });
            }
            assert!(crisp.iter().any(|p| p[3] == 255));
        }
    }

    #[test]
    fn outline_and_shadow_are_composited_then_faded_once() {
        let mut settings = json!({
            "text": "F", "font": "tiny", "opacity": 50, "color": [255, 0, 0],
            "outline": 1, "outline_color": [0, 255, 0],
            "shadow": true, "shadow_color": [0, 0, 255], "shadow_x": -2, "shadow_y": 2
        });
        let size = (7, 9);
        let text = Text::new(&settings, size);
        let pixels = frame(&text, size, 0);
        assert_eq!(pixels[0], [0; 4]);
        assert_eq!(pixels[2], [0, 255, 0, 128]);
        assert_eq!(pixels[10], [255, 0, 0, 128]);
        assert_eq!(pixels[14], [0, 0, 255, 128]);
        assert_eq!(pixels[24], [255, 0, 0, 128]);
        assert!(pixels.iter().all(|p| p[3] == 0 || p[3] == 128));
        assert!(text.retained_bytes() >= 3 * 5 + 5 * 7);
        settings["opacity"] = json!(0);
        assert!(
            frame(&Text::new(&settings, size), size, 0)
                .iter()
                .all(|&p| p == [0; 4])
        );
    }

    #[test]
    fn shadow_spread_extends_the_outline_and_scrolls_only_when_needed() {
        let mut settings = json!({
            "text": "F", "font": "tiny", "outline": 1, "opacity": 50,
            "shadow": true, "shadow_color": [0, 0, 255], "shadow_x": 1, "shadow_y": -3,
            "scroll": true, "speed": 100
        });
        let size = (9, 12);
        let old = Text::new(&settings, size);
        settings["shadow_size"] = json!(0);
        assert_eq!(
            frame(&old, size, 0),
            frame(&Text::new(&settings, size), size, 0)
        );
        settings["shadow_size"] = json!(2);
        let wide = Text::new(&settings, size);
        assert_eq!(wide.style.width, 9);
        assert!(!wide.animated());
        let pixels = frame(&wide, size, 0);
        assert_eq!(pixels[0], [0, 0, 255, 128]);
        assert_eq!(pixels[8], [0, 0, 255, 128]);
        assert_eq!(pixels[11 * 9 + 1], [0, 0, 0, 128]);
        assert!(wide.retained_bytes() >= old.retained_bytes() + 9 * 11);
        for direction in ["left", "right"] {
            settings["direction"] = json!(direction);
            let size = (8, 12);
            let scrolling = Text::new(&settings, size);
            assert_eq!(scrolling.duration_ms(), Some(410));
            assert!(frame(&scrolling, size, 160).iter().any(|p| p[3] != 0));
            assert!(frame(&scrolling, size, 170).iter().all(|p| p[3] == 0));
        }
        settings["shadow"] = json!(false);
        let disabled = Text::new(&settings, size);
        assert_eq!(disabled.style.width, 5);
        assert_eq!(disabled.retained_bytes(), old.retained_bytes());
    }

    #[test]
    fn dither_uses_the_selected_opacity_and_leaves_clear_pixels_empty() {
        let size = (7, 9);
        let mut settings = json!({
            "text": "F", "font": "tiny", "outline": 2, "edges": "dither", "shadow_x": 8, "shadow_y": -8
        });
        for (opacity, expected) in [(0, 0), (25, 4), (50, 8), (75, 12), (100, 16)] {
            settings["opacity"] = json!(opacity);
            let text = Text::new(&settings, size);
            assert_eq!(text.style.width, 7);
            let pixels = frame(&text, size, 0);
            let patch = pixels
                .as_chunks::<7>()
                .0
                .iter()
                .take(4)
                .flat_map(|row| &row[..4]);
            assert_eq!(patch.filter(|p| p[3] == 255).count(), expected);
            assert_eq!(pixels.last(), Some(&[0; 4]));
        }
    }

    #[test]
    fn dither_moves_with_the_design_and_single_pass_includes_the_entire_shadow() {
        let size = (16, 16);
        for direction in ["left", "right"] {
            let settings = json!({
                "text": "FX", "font": "arcade", "opacity": 50, "edges": "dither",
                "scroll": true, "speed": 100, "direction": direction,
                "outline": 1, "shadow": true, "shadow_x": -3, "shadow_y": 2
            });
            let text = Text::new(&settings, size);
            assert_eq!(text.strip.width, 15);
            assert_eq!(text.style.width, 20);
            assert!(text.animated());
            assert_eq!(text.duration_ms(), Some(600));
            let mut previous = frame(&text, size, 0);
            assert!(previous.iter().all(|&p| p == [0; 4]));
            let mut ink = 0;
            for step in 1..=36 {
                let next = frame(&text, size, step * 10);
                for (row, old) in next
                    .as_chunks::<16>()
                    .0
                    .iter()
                    .zip(previous.as_chunks::<16>().0)
                {
                    if direction == "right" {
                        assert_eq!(row[1..], old[..15]);
                    } else {
                        assert_eq!(row[..15], old[1..]);
                    }
                }
                assert!(next.iter().all(|p| p[3] == 0 || p[3] == 255));
                ink += next.iter().filter(|p| p[3] != 0).count();
                previous = next;
            }
            assert!(ink > 0 && ink <= 20 * 16 * 16 / 2);
            assert!(previous.iter().all(|&p| p == [0; 4]));
        }
    }
}
