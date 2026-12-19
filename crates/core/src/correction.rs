use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorCorrection {
    pub saturation: i16,
    pub brightness: i16,
    pub contrast: i16,
    pub hue: i16,
}

impl Default for ColorCorrection {
    fn default() -> Self {
        Self {
            saturation: 100,
            brightness: 0,
            contrast: 100,
            hue: 0,
        }
    }
}

impl ColorCorrection {
    pub fn is_neutral(&self) -> bool {
        *self == Self::default()
    }

    pub(crate) fn apply(&self, pixels: &mut [[u8; 4]]) {
        if self.is_neutral() {
            return;
        }
        let hue = f32::from(self.hue) / 60.0;
        let saturation = f32::from(self.saturation.clamp(0, 200)) / 100.0;
        let contrast = f32::from(self.contrast.clamp(0, 200)) / 100.0;
        let midpoint = 127.5 + f32::from(self.brightness.clamp(-100, 100)) * 2.55;
        for pixel in pixels {
            if pixel[3] == 0 {
                continue;
            }
            let [r, g, b, _] = pixel.map(f32::from);
            let rgb = if hue == 0.0 {
                [r, g, b]
            } else {
                shift_hue(r, g, b, hue)
            };
            let gray = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
            for (dest, v) in pixel.iter_mut().zip(rgb) {
                let color = gray + (v - gray) * saturation;
                *dest = ((color - 127.5) * contrast + midpoint).round() as u8;
            }
        }
    }
}

fn shift_hue(r: f32, g: f32, b: f32, offset: f32) -> [f32; 3] {
    let high = r.max(g).max(b);
    let low = r.min(g).min(b);
    let span = high - low;
    if span == 0.0 {
        return [r, g, b];
    }
    let h = if high == r {
        (g - b) / span
    } else if high == g {
        (b - r) / span + 2.0
    } else {
        (r - g) / span + 4.0
    };
    let sector = (h + offset).rem_euclid(6.0);
    let step = sector.fract() * span;
    match sector as u8 {
        0 => [high, low + step, low],
        1 => [high - step, high, low],
        2 => [low, high, low + step],
        3 => [low, high - step, high],
        4 => [low + step, low, high],
        _ => [high, low, high - step],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Layer;

    #[test]
    fn legacy_media_stays_neutral_and_corrections_round_trip() {
        let mut layer: Layer = serde_json::from_str(r#"{"kind":"media"}"#).unwrap();
        assert!(layer.correction.is_neutral());
        assert!(
            serde_json::to_value(&layer)
                .unwrap()
                .get("correction")
                .is_none()
        );
        layer.correction.saturation = 175;
        let copy: Layer = serde_json::from_value(serde_json::to_value(&layer).unwrap()).unwrap();
        assert_eq!(copy, layer);
    }

    #[test]
    fn corrects_straight_rgb_before_compositing_and_preserves_alpha() {
        let mut pixels = [[61, 71, 81, 127], [0, 0, 0, 0], [255, 0, 0, 255]];
        ColorCorrection {
            hue: -120,
            ..Default::default()
        }
        .apply(&mut pixels);
        assert_eq!(pixels, [[71, 81, 61, 127], [0, 0, 0, 0], [0, 0, 255, 255]]);
        ColorCorrection {
            brightness: 10,
            contrast: 0,
            ..Default::default()
        }
        .apply(&mut pixels);
        assert_eq!(pixels, [[153, 153, 153, 127], [0; 4], [153, 153, 153, 255]]);
    }
}
