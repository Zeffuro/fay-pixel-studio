use super::{BLACK, Content, Pixel, Ticker};
use pixel_core::{NativeText, TextEffect, TextTile};

const CLEAR_MS: u64 = 240;
const MAX_WIDTH: usize = 2032;
const MIN_TAIL: usize = 144;

pub(in crate::cards::render) struct Banner {
    pub(in crate::cards::render) text: NativeText,
    pub(in crate::cards::render) duration_ms: u64,
    visible: usize,
}

impl Banner {
    pub(in crate::cards::render) fn retained_bytes(&self) -> usize {
        self.text.tiles.capacity() * size_of::<TextTile>()
            + self
                .text
                .tiles
                .iter()
                .filter(|t| matches!(t, TextTile::Image(_)))
                .count()
                * 768
    }

    pub(in crate::cards::render) fn paint(&self, ms: u64, pixels: &mut [Pixel]) {
        pixels.fill(BLACK);
        let mut left = 64 - (ms * u64::from(self.text.speed) / 2000) as i32;
        for tile in &self.text.tiles[..self.visible] {
            if left >= 64 {
                break;
            }
            let width = match tile {
                TextTile::Glyph(_) => 8,
                TextTile::Image(_) => 16,
            };
            for x in (-left).max(0)..width.min(64 - left) {
                for y in 0..16 {
                    let [r, g, b] = match tile {
                        TextTile::Glyph(bits) if bits[y] & (1 << x) != 0 => self.text.foreground,
                        TextTile::Glyph(_) => continue,
                        TextTile::Image(image) => image[y * 16 + x as usize],
                    };
                    pixels[y * 64 + (left + x) as usize] = [r, g, b, 255];
                }
            }
            left += width;
        }
    }
}

impl Ticker {
    pub(in crate::cards::render) fn panel_banner(&self, speed: u32) -> Option<Banner> {
        if self.still
            || self.right
            || self.size != (64, 16)
            || !(12..=50).contains(&speed)
            || self.width as usize > MAX_WIDTH - MIN_TAIL
        {
            return None;
        }
        let mut tiles = Vec::new();
        let mut images = 0;
        let mut end = 0;
        let mut text = Vec::<u16>::new();
        for part in &self.parts {
            text.resize(text.len() + (part.start - end) as usize, 0);
            end = part.start + part.width;
            match &part.content {
                Content::Text(label) => {
                    let height = (label.height * self.scale).min(16);
                    for x in 0..part.width {
                        let mut column = 0;
                        for row in 0..height {
                            let y = row * label.height / height;
                            let alpha = label.mask[(y * label.width + x / self.scale) as usize];
                            if alpha >= 96 {
                                column |= 1 << (row + (16 - height) / 2);
                            }
                        }
                        text.push(column);
                    }
                }
                Content::Image(pixels) => {
                    images += 1;
                    if images > 16 {
                        return None;
                    }
                    flush(&mut tiles, &mut text);
                    let width = part.width as usize;
                    let mut rgb = Box::new([[0; 3]; 256]);
                    for (y, row) in pixels.chunks_exact(width).enumerate() {
                        for (x, &[r, g, b, _]) in row.iter().enumerate() {
                            rgb[16 * y + (16 - width) / 2 + x] = [r, g, b];
                        }
                    }
                    tiles.push(TextTile::Image(rgb));
                }
            }
        }
        if images == 0 {
            return None;
        }
        text.resize(text.len() + (self.width - end) as usize, 0);
        flush(&mut tiles, &mut text);
        let visible = tiles.len();
        // One image is one firmware block but travels twice as far as a glyph.
        let width = (visible + images) * 8;
        let tail = MAX_WIDTH.checked_sub(width)?.min((2 * width).max(384));
        if tail < MIN_TAIL {
            return None;
        }
        let duration_ms = ((width as u64 + 64) * 1000).div_ceil(u64::from(speed)) + CLEAR_MS;
        if duration_ms > 45_000 {
            return None;
        }
        tiles.resize(visible + tail / 8, TextTile::Glyph([0; 16]));
        Some(Banner {
            text: NativeText {
                tiles,
                foreground: self.tint,
                effect: TextEffect::Left,
                speed: (speed * 2) as u8,
            },
            visible,
            duration_ms,
        })
    }
}

fn flush(tiles: &mut Vec<TextTile>, columns: &mut Vec<u16>) {
    for chunk in columns.chunks(8) {
        let mut rows = [0; 16];
        for (x, column) in chunk.iter().enumerate() {
            for (y, row) in rows.iter_mut().enumerate() {
                if column & (1 << y) != 0 {
                    *row |= 1 << x;
                }
            }
        }
        tiles.push(TextTile::Glyph(rows));
    }
    columns.clear();
}
