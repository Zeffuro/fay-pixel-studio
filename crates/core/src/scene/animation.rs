use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Keyframe {
    pub ms: u64,
    pub offset: [i32; 2],
    pub rotation: f32,
    pub opacity: u8,
    pub color: Option<[u8; 3]>,
}

impl Default for Keyframe {
    fn default() -> Self {
        Self {
            ms: 0,
            offset: [0; 2],
            rotation: 0.,
            opacity: 100,
            color: None,
        }
    }
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Animation {
    pub keys: Vec<Keyframe>,
    pub repeat: bool,
}

impl Animation {
    pub const MAX_KEYS: usize = 256;
    pub const MAX_MS: u64 = 3_600_000;

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.keys.len() <= Self::MAX_KEYS
                && self.keys.windows(2).all(|p| p[0].ms < p[1].ms)
                && self.keys.iter().all(|k| k.ms <= Self::MAX_MS
                    && k.opacity <= 100
                    && k.rotation.abs() <= 36000.),
            "Invalid layer keyframes"
        );
        Ok(())
    }

    pub(super) fn at(&self, mut ms: u64) -> Pose {
        if self.repeat
            && let Some(last) = self.keys.last()
            && last.ms != 0
        {
            ms %= last.ms;
        }
        let i = self.keys.partition_point(|k| k.ms <= ms);
        let a = i.checked_sub(1).map(|i| self.keys[i]).unwrap_or_default();
        let b = self.keys.get(i).copied().unwrap_or(a);
        let ratio = if b.ms > a.ms {
            (ms - a.ms) as f64 / (b.ms - a.ms) as f64
        } else {
            0.
        };
        let mix = |x: f64, y: f64| x + (y - x) * ratio;
        let (color, strength) = match (a.color, b.color) {
            (Some(x), Some(y)) => (
                std::array::from_fn(|i| mix(x[i] as f64, y[i] as f64).round() as u8),
                255,
            ),
            (Some(x), None) => (x, ((1. - ratio) * 255.).round() as u8),
            (None, Some(y)) => (y, (ratio * 255.).round() as u8),
            (None, None) => ([0; 3], 0),
        };
        Pose {
            offset: std::array::from_fn(|i| {
                mix(a.offset[i] as f64, b.offset[i] as f64).round() as i32
            }),
            rotation: mix(a.rotation as f64, b.rotation as f64) as f32,
            opacity: mix(a.opacity as f64, b.opacity as f64).round() as u8,
            color,
            strength,
        }
    }
}

pub(super) struct Pose {
    pub offset: [i32; 2],
    pub rotation: f32,
    pub opacity: u8,
    color: [u8; 3],
    strength: u8,
}

impl Pose {
    pub fn recolor(&self, mut pixel: [u8; 4]) -> [u8; 4] {
        let n = u32::from(self.strength);
        if n != 0 {
            for (p, target) in pixel.iter_mut().zip(self.color) {
                *p = ((u32::from(*p) * (255 - n) + u32::from(target) * n + 127) / 255) as u8;
            }
        }
        pixel
    }
}
