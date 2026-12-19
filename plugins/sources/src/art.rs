use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod drawing;
mod playback;
#[cfg(test)]
mod tests;
pub use drawing::{Drawing, MAX_LAYERS};
pub(super) use playback::descriptor;

pub const MAX_SIDE: u32 = 512;
pub const MAX_FRAMES: usize = 1200;
pub const MAX_PIXELS: usize = 262_144;
pub const MAX_TWEEN: usize = 60;

pub type Bounds = [u32; 4];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    pub width: u32,
    pub height: u32,
    pub frames: Vec<Frame>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub ms: u32,
    pub pixels: BTreeMap<u32, [u8; 4]>,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            ms: 200,
            pixels: BTreeMap::new(),
        }
    }
}

fn pair(value: &Value) -> Result<&[Value; 2]> {
    value
        .as_array()
        .and_then(|v| v.as_slice().try_into().ok())
        .context("Expected a pixel art pair")
}

fn integer(value: &Value) -> Result<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .context("Invalid pixel art number")
}

fn parse_color(value: &Value) -> Result<[u8; 4]> {
    let hex = value
        .as_str()
        .and_then(|s| s.strip_prefix('#'))
        .context("Expected a hex color")?;
    ensure!(
        matches!(hex.len(), 6 | 8) && hex.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid pixel art color"
    );
    let color = u32::from_str_radix(hex, 16)?;
    Ok(if hex.len() == 6 {
        (color << 8) | 255
    } else {
        color
    }
    .to_be_bytes())
}

pub fn normalize(value: &Value) -> Result<String> {
    Ok(serde_json::to_string(&Drawing::decode(value)?.encode())?)
}

impl Clip {
    pub fn blank(width: u32, height: u32) -> Self {
        Self {
            width: width.clamp(1, MAX_SIDE),
            height: height.clamp(1, MAX_SIDE),
            frames: vec![Frame::default()],
        }
    }

    pub fn decode(value: &Value) -> Result<Self> {
        let mut drawing = Drawing::decode(value)?;
        if matches!(drawing.layers.as_slice(), [(_, true, 255, _)]) {
            return Ok(drawing.layers.remove(0).3);
        }
        Ok(drawing.flatten())
    }

    fn read(data: &Value, remaining: &mut usize) -> Result<Self> {
        let [w, h] = pair(&data["size"])?;
        let width = u32::try_from(integer(w)?)?;
        let height = u32::try_from(integer(h)?)?;
        ensure!(
            (1..=MAX_SIDE).contains(&width) && (1..=MAX_SIDE).contains(&height),
            "Invalid pixel art dimensions"
        );
        let colors = data["colors"]
            .as_array()
            .context("Missing pixel art palette")?;
        ensure!(colors.len() <= MAX_PIXELS, "Pixel art palette too large");
        let colors = colors.iter().map(parse_color).collect::<Result<Vec<_>>>()?;
        let rows = data["frames"]
            .as_array()
            .context("Missing pixel art frames")?;
        ensure!(rows.len() <= MAX_FRAMES, "Too many pixel art frames");
        let mut frames = Vec::with_capacity(rows.len());
        for row in rows {
            let [ms, entries] = pair(row)?;
            let ms = integer(ms)?.clamp(50, 30_000) as u32;
            let entries = entries.as_array().context("Missing pixel art entries")?;
            *remaining = remaining
                .checked_sub(entries.len())
                .context("Too many pixel art entries")?;
            let mut pixels = BTreeMap::new();
            for entry in entries {
                let [position, index] = pair(entry)?;
                let position = integer(position)?;
                if (0..i64::from(width * height)).contains(&position) {
                    let index = usize::try_from(integer(index)?)?;
                    let color = colors.get(index).context("Unknown pixel art color")?;
                    pixels.insert(position as u32, *color);
                }
            }
            frames.push(Frame { ms, pixels });
        }
        if frames.is_empty() {
            frames.push(Frame::default());
        }
        Ok(Self {
            width,
            height,
            frames,
        })
    }

    pub fn encode(&self) -> Value {
        let mut palette = Vec::new();
        let mut indices = BTreeMap::new();
        let mut frames = Vec::with_capacity(self.frames.len());
        for frame in &self.frames {
            let mut entries = Vec::with_capacity(frame.pixels.len());
            for (&position, &color) in &frame.pixels {
                let index = indices.entry(color).or_insert_with(|| {
                    let [r, g, b, a] = color;
                    palette.push(Value::String(if a == 255 {
                        format!("#{r:02x}{g:02x}{b:02x}")
                    } else {
                        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
                    }));
                    palette.len() - 1
                });
                entries.push(json!([position, *index]));
            }
            frames.push(Value::Array(vec![frame.ms.into(), Value::Array(entries)]));
        }
        let mut data = json!({"size": [self.width, self.height]});
        data["colors"] = Value::Array(palette);
        data["frames"] = Value::Array(frames);
        data
    }

    pub fn pixel_count(&self) -> usize {
        self.frames.iter().map(|f| f.pixels.len()).sum()
    }

    pub fn duration_ms(&self) -> u64 {
        self.frames.iter().map(|f| u64::from(f.ms)).sum()
    }

    pub fn frame_index(&self, ms: u64, repeat: bool) -> usize {
        let mut time = if repeat {
            ms % self.duration_ms().max(1)
        } else {
            ms
        };
        for (index, frame) in self.frames.iter().enumerate() {
            if time < u64::from(frame.ms) {
                return index;
            }
            time -= u64::from(frame.ms);
        }
        self.frames.len().saturating_sub(1)
    }

    fn clipped(&self, [x, y, right, bottom]: Bounds) -> Bounds {
        let right = right.min(self.width);
        let bottom = bottom.min(self.height);
        [x.min(right), y.min(bottom), right, bottom]
    }

    fn selection(
        &self,
        frame: usize,
        [left, top, right, bottom]: Bounds,
    ) -> BTreeMap<u32, [u8; 4]> {
        let Some(frame) = self.frames.get(frame) else {
            return BTreeMap::new();
        };
        frame
            .pixels
            .iter()
            .filter_map(|(&p, &color)| {
                ((left..right).contains(&(p % self.width))
                    && (top..bottom).contains(&(p / self.width)))
                .then_some((p, color))
            })
            .collect()
    }

    fn offset(&self, [x, y, right, bottom]: Bounds, dx: i32, dy: i32) -> (i32, i32) {
        (
            dx.clamp(-(x as i32), (self.width - right) as i32),
            dy.clamp(-(y as i32), (self.height - bottom) as i32),
        )
    }

    pub fn move_selection(&mut self, frame: usize, area: Bounds, dx: i32, dy: i32) -> Bounds {
        let area = self.clipped(area);
        let (dx, dy) = self.offset(area, dx, dy);
        if (dx, dy) == (0, 0) || frame >= self.frames.len() {
            return area;
        }
        let pixels = self.selection(frame, area);
        let target = &mut self.frames[frame].pixels;
        for p in pixels.keys() {
            target.remove(p);
        }
        let delta = dy * self.width as i32 + dx;
        for (p, color) in pixels {
            target.insert(p.checked_add_signed(delta).unwrap(), color);
        }
        let [x, y, right, bottom] = area;
        [
            x.saturating_add_signed(dx),
            y.saturating_add_signed(dy),
            right.saturating_add_signed(dx),
            bottom.saturating_add_signed(dy),
        ]
    }

    pub fn split(&mut self, frame: usize, area: Bounds) -> Option<Clip> {
        let pixels = self.selection(frame, self.clipped(area));
        if pixels.is_empty() {
            return None;
        }
        let mut frames: Vec<_> = self
            .frames
            .iter()
            .map(|f| Frame {
                ms: f.ms,
                ..Frame::default()
            })
            .collect();
        for p in pixels.keys() {
            self.frames[frame].pixels.remove(p);
        }
        frames[frame].pixels = pixels;
        Some(Self {
            width: self.width,
            height: self.height,
            frames,
        })
    }

    pub fn crop(&self, area: Bounds) -> Clip {
        let area = self.clipped(area);
        let [x, y, right, bottom] = area;
        let width = (right - x).max(1);
        let height = (bottom - y).max(1);
        let frames = self
            .frames
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let pixels = self
                    .selection(i, area)
                    .into_iter()
                    .map(|(p, color)| ((p / self.width - y) * width + (p % self.width - x), color))
                    .collect();
                Frame { ms: f.ms, pixels }
            })
            .collect();
        Self {
            width,
            height,
            frames,
        }
    }

    pub fn copy_next(&mut self, frame: usize, area: Bounds) -> bool {
        let pixels = self.selection(frame, self.clipped(area));
        if pixels.is_empty() {
            return false;
        }
        let next = frame + 1;
        let added = match self.frames.get(next) {
            Some(target) => pixels
                .keys()
                .filter(|p| !target.pixels.contains_key(p))
                .count(),
            None if next >= MAX_FRAMES => return false,
            None => pixels.len(),
        };
        if self.pixel_count() + added > MAX_PIXELS {
            return false;
        }
        if next == self.frames.len() {
            self.frames.push(Frame {
                ms: self.frames[frame].ms,
                ..Frame::default()
            });
        }
        self.frames[next].pixels.extend(pixels);
        true
    }

    pub fn tween(&mut self, frame: usize, area: Bounds, dx: i32, dy: i32, count: usize) -> Bounds {
        let area = self.clipped(area);
        let steps = count.min(MAX_TWEEN) + 1;
        let Some(base) = self.frames.get(frame) else {
            return area;
        };
        if self.frames.len() + steps > MAX_FRAMES
            || self.pixel_count() + steps * base.pixels.len() > MAX_PIXELS
            || self.selection(frame, area).is_empty()
        {
            return area;
        }
        let (dx, dy) = self.offset(area, dx, dy);
        let copies = std::iter::repeat_n(base.clone(), steps);
        self.frames.splice(frame + 1..frame + 1, copies);
        let mut result = area;
        for step in 1..=steps {
            let shift =
                |d: i32| (f64::from(d) * step as f64 / steps as f64).round_ties_even() as i32;
            result = self.move_selection(frame + step, area, shift(dx), shift(dy));
        }
        result
    }
}
