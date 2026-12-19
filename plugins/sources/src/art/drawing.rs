use super::{Clip, Frame, MAX_PIXELS, integer};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub const MAX_LAYERS: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drawing {
    pub layers: Vec<(String, bool, u8, Clip)>,
}

impl From<Clip> for Drawing {
    fn from(clip: Clip) -> Self {
        Self {
            layers: vec![(String::new(), true, 255, clip)],
        }
    }
}

impl Drawing {
    pub fn decode(value: &Value) -> Result<Self> {
        let parsed;
        let data = if let Some(text) = value.as_str() {
            ensure!(
                text.len() <= 8 * 1024 * 1024,
                "Pixel art data exceeds 8 MiB"
            );
            parsed = serde_json::from_str::<Value>(text)?;
            &parsed
        } else {
            value
        };
        let mut remaining = MAX_PIXELS;
        let Some(layers) = data.get("layers") else {
            return Ok(Self::from(Clip::read(data, &mut remaining)?));
        };
        let layers = layers.as_array().context("Expected pixel art layers")?;
        ensure!(
            (1..=MAX_LAYERS).contains(&layers.len()),
            "Invalid pixel art layer count"
        );
        let mut drawing = Self {
            layers: Vec::with_capacity(layers.len()),
        };
        for layer in layers {
            let name = layer["name"]
                .as_str()
                .context("Missing pixel art layer name")?;
            ensure!(
                name.chars().nth(128).is_none(),
                "Pixel art layer name exceeds 128 characters"
            );
            let visible = layer["visible"]
                .as_bool()
                .context("Invalid pixel art layer visibility")?;
            let opacity =
                u8::try_from(integer(&layer["opacity"])?).context("Invalid pixel art opacity")?;
            let clip = Clip::read(&layer["clip"], &mut remaining)?;
            if let Some((_, _, _, base)) = drawing.layers.first() {
                ensure!(
                    base.width == clip.width
                        && base.height == clip.height
                        && base
                            .frames
                            .iter()
                            .map(|f| f.ms)
                            .eq(clip.frames.iter().map(|f| f.ms)),
                    "Pixel art layers need matching dimensions and frame times"
                );
            }
            drawing
                .layers
                .push((name.to_owned(), visible, opacity, clip));
        }
        Ok(drawing)
    }

    pub fn encode(&self) -> Value {
        if let [(name, true, 255, clip)] = self.layers.as_slice()
            && name.is_empty()
        {
            return clip.encode();
        }
        let mut data = json!({});
        data["layers"] = self
            .layers
            .iter()
            .map(|(name, visible, opacity, clip)| {
                let mut layer = json!({"name": name, "visible": visible, "opacity": opacity});
                layer["clip"] = clip.encode();
                layer
            })
            .collect();
        data
    }

    pub fn pixel_count(&self) -> usize {
        self.layers
            .iter()
            .map(|(_, _, _, clip)| clip.pixel_count())
            .sum()
    }

    pub fn composite(&self, index: usize) -> Frame {
        let Some(base) = self
            .layers
            .first()
            .and_then(|layer| layer.3.frames.get(index))
        else {
            return Frame::default();
        };
        let mut result = Frame {
            ms: base.ms,
            ..Frame::default()
        };
        for (_, visible, opacity, clip) in &self.layers {
            if !visible || *opacity == 0 {
                continue;
            }
            let Some(frame) = clip.frames.get(index) else {
                continue;
            };
            for (&pos, &rgba) in &frame.pixels {
                if rgba[3] == 0 {
                    continue;
                }
                let below = result.pixels.get(&pos).copied().unwrap_or_default();
                let color = over(below, rgba, *opacity);
                if color[3] > 0 {
                    result.pixels.insert(pos, color);
                }
            }
        }
        result
    }

    pub fn flatten(&self) -> Clip {
        let Some((_, _, _, base)) = self.layers.first() else {
            return Clip::blank(1, 1);
        };
        Clip {
            width: base.width,
            height: base.height,
            frames: (0..base.frames.len()).map(|i| self.composite(i)).collect(),
        }
    }
}

fn over(below: [u8; 4], above: [u8; 4], opacity: u8) -> [u8; 4] {
    // Aseprite rounds alpha first and truncates the signed channel change toward zero.
    let top = (i32::from(above[3]) * i32::from(opacity) + 127) / 255;
    if top == 0 {
        return below;
    }
    let total = top + (i32::from(below[3]) * (255 - top) + 127) / 255;
    let mut result = [0, 0, 0, total as u8];
    for channel in 0..3 {
        let base = i32::from(below[channel]);
        result[channel] = (base + (i32::from(above[channel]) - base) * top / total) as u8;
    }
    result
}

#[test]
fn half_opacity_normal_blend_matches_aseprite_export() {
    let night = [8, 24, 48, 255];
    assert_eq!(over(night, [255, 64, 32, 255], 128), [131, 44, 40, 255]);
    assert_eq!(over(night, [255, 232, 136, 255], 128), [131, 128, 92, 255]);
    assert_eq!(over(night, [245, 190, 80, 1], 1), night);
}
