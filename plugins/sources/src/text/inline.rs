use super::{Lettering, Strip, Style};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;

struct Item {
    color: [u8; 3],
    icon: Option<usize>,
    x: i32,
}

pub(super) struct Frame {
    until: u64,
    pub strip: Strip,
    pub colors: Vec<[u8; 3]>,
    pub style: Style,
}

pub(super) struct Inline {
    items: Vec<Item>,
    icons: Vec<Vec<Frame>>,
    pub colors: Vec<[u8; 3]>,
    pub edge: i32,
}

impl Inline {
    pub fn read(settings: &Value, height: u32, lettering: Lettering) -> Option<(String, Self)> {
        let runs = settings["_runs"].as_array()?;
        if !matches!(settings["input"].as_str(), None | Some("literal")) {
            return None;
        }
        let icons = settings["_icons"].as_array().map_or(&[][..], Vec::as_slice);
        if icons.len() > 16 {
            return None;
        }
        let mut budget = 480usize;
        for icon in icons {
            let count = icon.as_array()?.len();
            if !(1..=120).contains(&count) {
                return None;
            }
            budget = budget.checked_sub(count)?;
        }
        let mut items = Vec::new();
        let mut text = String::new();
        let mut space = false;
        let mut used = [false; 16];
        let mut symbols = Vec::new();
        'runs: for run in runs.iter().take(300) {
            let color = match run.get("color") {
                None => lettering.color,
                Some(value) => {
                    let [r, g, b] = value.as_array()?.as_slice() else {
                        return None;
                    };
                    let byte = |v: &Value| u8::try_from(v.as_u64()?).ok();
                    [byte(r)?, byte(g)?, byte(b)?]
                }
            };
            let (chars, icon) = match (
                run.get("text"),
                run.get("icon"),
                run.get("symbol"),
                run.get("spaces"),
            ) {
                (Some(value), None, None, None) => (value.as_str()?, None),
                (None, Some(index), None, None) => {
                    let index = usize::try_from(index.as_u64()?).ok()?;
                    icons.get(index)?;
                    used[index] = true;
                    (" ", Some(index))
                }
                (None, None, Some(rows), None) => {
                    let rows: &[Value; 7] = rows.as_array()?.as_slice().try_into().ok()?;
                    let mut bits = [0; 7];
                    for (dst, src) in bits.iter_mut().zip(rows) {
                        *dst = u8::try_from(src.as_u64()?).ok()?;
                    }
                    let index = if let Some(i) = symbols.iter().position(|s| *s == (bits, color)) {
                        i
                    } else {
                        if symbols.len() == 32 {
                            return None;
                        }
                        symbols.push((bits, color));
                        symbols.len() - 1
                    };
                    (" ", Some(icons.len() + index))
                }
                (None, None, None, Some(value)) => {
                    let n = value.as_u64().filter(|n| (1..=80).contains(n))? as usize;
                    for _ in 0..n + usize::from(space) {
                        if items.len() == 300 {
                            break 'runs;
                        }
                        text.push(' ');
                        items.push(Item {
                            color,
                            icon: None,
                            x: 0,
                        });
                    }
                    space = false;
                    if items.len() == 300 {
                        break;
                    }
                    continue;
                }
                _ => return None,
            };
            for ch in chars.chars() {
                if icon.is_none() && ch.is_whitespace() {
                    space = !items.is_empty();
                    continue;
                }
                if space {
                    if items.len() >= 299 {
                        break 'runs;
                    }
                    text.push(' ');
                    items.push(Item {
                        color,
                        icon: None,
                        x: 0,
                    });
                    space = false;
                }
                text.push(ch);
                items.push(Item { color, icon, x: 0 });
                if items.len() == 300 {
                    break 'runs;
                }
            }
        }
        if items.is_empty() {
            return None;
        }
        let size = settings["size"].as_u64().unwrap_or_default();
        let edge = if !used.contains(&true) {
            0
        } else if size == 0 {
            height.min(16)
        } else {
            size.min(16) as u32
        };
        let mut frames = Vec::new();
        for (i, icon) in icons.iter().enumerate() {
            let mut sequence = Vec::new();
            if used[i] {
                let mut until = 0u64;
                for frame in icon.as_array()? {
                    let [delay, data] = frame.as_array()?.as_slice() else {
                        return None;
                    };
                    until = until.checked_add(delay.as_u64().filter(|&ms| ms > 0)?)?;
                    sequence.push(Frame::decode(data.as_str()?, until, edge, lettering)?);
                }
            }
            frames.push(sequence);
        }
        let symbol_edge = if symbols.is_empty() {
            0
        } else {
            height.min(16)
        };
        for (bits, color) in symbols {
            frames.push(vec![Frame::symbol(bits, color, symbol_edge, lettering)]);
        }
        Some((
            text,
            Self {
                items,
                icons: frames,
                colors: vec![],
                edge: edge.max(symbol_edge) as i32,
            },
        ))
    }

    pub fn animated(&self) -> bool {
        self.icons.iter().any(|frames| frames.len() > 1)
    }

    pub fn retained_bytes(&self) -> usize {
        self.items.capacity() * size_of::<Item>()
            + self.colors.capacity() * 3
            + self.icons.capacity() * size_of::<Vec<Frame>>()
            + self
                .icons
                .iter()
                .map(|seq| {
                    seq.capacity() * size_of::<Frame>()
                        + seq
                            .iter()
                            .map(|f| {
                                f.strip.mask.capacity()
                                    + f.colors.capacity() * 3
                                    + f.style.retained_bytes()
                            })
                            .sum::<usize>()
                })
                .sum::<usize>()
    }

    pub fn place_icon(&mut self, index: usize, x: i32) -> Option<i32> {
        let item = &mut self.items[index];
        let icon = item.icon?;
        item.x = x;
        Some(self.icons[icon][0].strip.width)
    }

    pub fn allocate(&mut self, left: i32, pixels: usize) {
        for item in &mut self.items {
            item.x -= left;
        }
        if pixels <= 32 * 1024 * 1024 {
            self.colors.resize(pixels, [0; 3]);
        }
    }

    pub fn tint(&mut self, item: usize, pixel: usize) {
        if let Some(dst) = self.colors.get_mut(pixel) {
            *dst = self.items[item].color;
        }
    }

    pub fn frames(&self, ms: u64) -> impl Iterator<Item = (i32, &Frame)> {
        self.items.iter().filter_map(move |item| {
            let frames = &self.icons[item.icon?];
            let at = ms % frames.last()?.until;
            Some((item.x, &frames[frames.partition_point(|f| f.until <= at)]))
        })
    }
}

impl Frame {
    fn symbol(bits: [u8; 7], color: [u8; 3], edge: u32, lettering: Lettering) -> Self {
        let mut mask = vec![0; (edge * edge) as usize];
        let side = if edge < 7 { edge } else { edge / 7 * 7 };
        let inset = (edge - side) / 2;
        for (y, row) in bits.into_iter().enumerate() {
            for x in 0..7 {
                if row & (64 >> x) != 0 {
                    let span = |n: u32| {
                        let start = inset + n * side / 7;
                        start..(inset + (n + 1) * side / 7).max(start + 1)
                    };
                    for dy in span(y as u32) {
                        for dx in span(x) {
                            mask[(dy * edge + dx) as usize] = 255;
                        }
                    }
                }
            }
        }
        let colors = vec![color; mask.len()];
        let mut strip = Strip {
            width: edge as i32,
            height: edge as i32,
            mask,
        };
        let style = lettering.prepare(&mut strip);
        Self {
            until: 100,
            strip,
            colors,
            style,
        }
    }

    fn decode(encoded: &str, until: u64, edge: u32, lettering: Lettering) -> Option<Self> {
        let mut bytes = [0; 16 * 16 * 4];
        if encoded.len() != 1368 || STANDARD.decode_slice(encoded, &mut bytes).ok()? != bytes.len()
        {
            return None;
        }
        let mut mask = Vec::with_capacity((edge * edge) as usize);
        let mut colors = Vec::with_capacity(mask.capacity());
        for y in 0..edge {
            for x in 0..edge {
                let sample = |n| (n * 16 + 8) / edge;
                let i = ((sample(y) * 16 + sample(x)) * 4) as usize;
                colors.push([bytes[i], bytes[i + 1], bytes[i + 2]]);
                mask.push(bytes[i + 3]);
            }
        }
        let mut strip = Strip {
            width: edge as i32,
            height: edge as i32,
            mask,
        };
        let style = lettering.prepare(&mut strip);
        Some(Self {
            strip,
            colors,
            style,
            until,
        })
    }
}

#[cfg(test)]
mod tests;
