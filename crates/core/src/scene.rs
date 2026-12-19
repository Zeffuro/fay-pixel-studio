use crate::{Registry, Source};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub name: String,
    pub layers: Vec<Layer>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layer {
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub settings: Value,
    pub origin: [i32; 2],
    pub size: Option<(u32, u32)>,
    pub angle: f32,
    pub flip: [bool; 2],
    pub opacity: u8,
    #[serde(skip_serializing_if = "crate::ColorCorrection::is_neutral")]
    pub correction: crate::ColorCorrection,
    pub visible: bool,
    pub locked: bool,
    pub tempo: u16,
    /// Left, top, right, bottom margins in layer pixels.
    pub crop: [u32; 4],
}

impl Default for Layer {
    fn default() -> Self {
        Self {
            kind: String::new(),
            name: String::new(),
            settings: Value::Null,
            origin: [0, 0],
            size: None,
            angle: 0.,
            flip: [false; 2],
            opacity: 100,
            correction: Default::default(),
            visible: true,
            locked: false,
            tempo: 100,
            crop: [0; 4],
        }
    }
}

impl Layer {
    fn same_content(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.settings == other.settings
            && self.origin == other.origin
            && self.size == other.size
            && self.angle == other.angle
            && self.flip == other.flip
            && self.opacity == other.opacity
            && self.correction == other.correction
            && self.visible == other.visible
            && self.locked == other.locked
            && self.tempo == other.tempo
            && self.crop == other.crop
    }

    pub fn fills_stage(&self, size: (u32, u32)) -> bool {
        self.origin == [0, 0]
            && self.size.unwrap_or(size) == size
            && self.angle == 0.
            && self.flip == [false; 2]
            && self.crop == [0; 4]
            && self.opacity == 100
            && self.tempo == 100
    }

    pub fn new(kind: &str, settings: Value) -> Self {
        Self {
            kind: kind.to_owned(),
            settings,
            ..Self::default()
        }
    }

    pub fn contains(&self, stage: (u32, u32), x: f32, y: f32) -> bool {
        Transform::new(self, stage).index(x, y).is_some()
    }

    fn validate(&self, stage: (u32, u32)) -> Result<()> {
        validate_size(self.size.unwrap_or(stage))?;
        ensure!(
            self.angle.is_finite() && self.opacity <= 100 && (1..=1000).contains(&self.tempo),
            "Invalid transform"
        );
        Ok(())
    }
}

struct Transform<'a> {
    layer: &'a Layer,
    w: u32,
    h: u32,
    sin: f32,
    cos: f32,
}

impl<'a> Transform<'a> {
    fn new(layer: &'a Layer, stage: (u32, u32)) -> Self {
        let (w, h) = layer.size.unwrap_or(stage);
        // Pixel centers can land exactly on a texel boundary at quarter turns.
        let (sin, cos) = match layer.angle.rem_euclid(360.0) {
            0.0 => (0.0, 1.0),
            90.0 => (1.0, 0.0),
            180.0 => (0.0, -1.0),
            270.0 => (-1.0, 0.0),
            _ => layer.angle.to_radians().sin_cos(),
        };
        Self {
            layer,
            w,
            h,
            sin,
            cos,
        }
    }
    fn index(&self, x: f32, y: f32) -> Option<usize> {
        let (cx, cy) = (self.w as f32 * 0.5, self.h as f32 * 0.5);
        let (x, y) = (
            x - self.layer.origin[0] as f32 - cx,
            y - self.layer.origin[1] as f32 - cy,
        );
        let u = (self.cos * x + self.sin * y + cx).floor();
        let v = (self.cos * y - self.sin * x + cy).floor();
        let [l, t, r, b] = self.layer.crop;
        if u < l as f32
            || v < t as f32
            || u >= self.w.saturating_sub(r) as f32
            || v >= self.h.saturating_sub(b) as f32
        {
            return None;
        }
        let (mut u, mut v) = (u as u32, v as u32);
        if self.layer.flip[0] {
            u = self.w - 1 - u
        }
        if self.layer.flip[1] {
            v = self.h - 1 - v
        }
        Some(v as usize * self.w as usize + u as usize)
    }
}

pub struct PreparedScene {
    size: (u32, u32),
    layers: Vec<(Layer, Box<dyn Source>)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SceneUpdate {
    Unchanged,
    Transformed,
    NeedsPreparation,
}

pub fn validate_size((w, h): (u32, u32)) -> Result<()> {
    ensure!(
        (1..=4096).contains(&w) && (1..=4096).contains(&h) && w * h <= 1_048_576,
        "Unsupported canvas {w} × {h}"
    );
    Ok(())
}

impl Scene {
    pub const MAX_LAYERS: usize = 128;

    pub fn same_content(&self, other: &Self) -> bool {
        self.name == other.name
            && self.layers.len() == other.layers.len()
            && self
                .layers
                .iter()
                .zip(&other.layers)
                .all(|(a, b)| a.same_content(b))
    }

    fn visible_layers(&self) -> impl Iterator<Item = &Layer> {
        self.layers.iter().filter(|l| l.visible && l.opacity > 0)
    }

    pub fn prepare(&self, registry: &Registry, size: (u32, u32)) -> Result<PreparedScene> {
        validate_size(size)?;
        ensure!(self.layers.len() <= Self::MAX_LAYERS, "Too many layers");
        let mut layers = Vec::new();
        let mut remaining = 256_usize * 1024 * 1024;
        for layer in self.visible_layers() {
            layer.validate(size)?;
            let dims = layer.size.unwrap_or(size);
            let source = registry
                .prepare(&layer.kind, &layer.settings, dims)
                .with_context(|| self.name.clone())?;
            remaining = remaining
                .checked_sub(source.retained_bytes())
                .context("Prepared sources exceed 256 MiB per scene")?;
            layers.push((layer.clone(), source));
        }
        Ok(PreparedScene { size, layers })
    }
}

#[derive(Default)]
pub struct Canvas {
    scratch: Vec<[u8; 4]>,
    pub rgb: Vec<[u8; 3]>,
}

impl PreparedScene {
    pub fn retained_source_bytes(&self) -> usize {
        self.layers
            .iter()
            .map(|(_, source)| source.retained_bytes())
            .sum()
    }

    /// Apply edits atomically only if every visible source can keep its prepared pixels.
    pub fn update_transforms(&mut self, scene: &Scene) -> Result<SceneUpdate> {
        ensure!(scene.layers.len() <= Scene::MAX_LAYERS, "Too many layers");
        let mut current = self.layers.iter();
        let mut changed = false;
        for layer in scene.visible_layers() {
            let Some((old, _)) = current.next() else {
                return Ok(SceneUpdate::NeedsPreparation);
            };
            if old.same_content(layer) {
                continue;
            }
            layer.validate(self.size)?;
            if old.kind != layer.kind
                || old.settings != layer.settings
                || old.size.unwrap_or(self.size) != layer.size.unwrap_or(self.size)
            {
                return Ok(SceneUpdate::NeedsPreparation);
            }
            changed = true;
        }
        if current.next().is_some() {
            return Ok(SceneUpdate::NeedsPreparation);
        }
        if !changed {
            return Ok(SceneUpdate::Unchanged);
        }
        for ((old, _), layer) in self.layers.iter_mut().zip(scene.visible_layers()) {
            *old = Layer {
                kind: std::mem::take(&mut old.kind),
                name: String::new(),
                settings: old.settings.take(),
                ..*layer
            };
        }
        Ok(SceneUpdate::Transformed)
    }

    pub fn native_text(&self) -> Option<&crate::NativeText> {
        self.native_source()?.native_text()
    }

    pub fn smooth_frames(&self) -> bool {
        self.full_source()
            .is_some_and(|source| source.smooth_frames())
    }

    pub fn panel_program(&self) -> Option<crate::PanelProgram> {
        self.native_source()?.panel_program()
    }

    fn native_source(&self) -> Option<&dyn Source> {
        self.full_source()
            .filter(|_| self.layers[0].0.correction.is_neutral())
    }

    fn full_source(&self) -> Option<&dyn Source> {
        let [(layer, source)] = self.layers.as_slice() else {
            return None;
        };
        if !layer.fills_stage(self.size) {
            return None;
        }
        Some(source.as_ref())
    }

    pub fn loop_duration_ms(&self) -> Option<u64> {
        // The clip samples the transformed scene, so spatial edits keep its period.
        match self.layers.as_slice() {
            [(layer, source)] if layer.tempo == 100 => source.loop_duration_ms(),
            _ => None,
        }
    }

    pub fn holds_last_frame(&self) -> bool {
        self.contributing_layers()
            .iter()
            .any(|(layer, source)| layer.tempo != 0 && source.holds_last_frame())
    }

    pub fn begin_cue(&mut self) -> Option<u64> {
        let start = self.layers.len() - self.contributing_layers().len();
        self.layers[start..]
            .iter_mut()
            .filter_map(|(layer, source)| {
                let duration = source.begin_cue()?;
                Some(
                    duration
                        .saturating_mul(100)
                        .div_ceil(u64::from(layer.tempo)),
                )
            })
            .max()
    }

    pub fn suggested_duration_ms(&self) -> Option<u64> {
        self.layers
            .iter()
            .filter_map(|(layer, source)| {
                let duration = source.duration_ms()?;
                Some(
                    duration
                        .saturating_mul(100)
                        .div_ceil(u64::from(layer.tempo)),
                )
            })
            .max()
    }

    fn contributing_layers(&self) -> &[(Layer, Box<dyn Source>)] {
        let start = self
            .layers
            .iter()
            .rposition(|(layer, source)| layer.fills_stage(self.size) && source.always_opaque())
            .unwrap_or(0);
        &self.layers[start..]
    }

    pub fn contributing_kinds(&self) -> impl Iterator<Item = &str> {
        self.contributing_layers()
            .iter()
            .map(|(layer, _)| layer.kind.as_str())
    }

    pub fn requires_live_input(&self) -> bool {
        self.contributing_layers()
            .iter()
            .any(|(_, s)| s.requires_live_input())
    }
    pub fn animated(&self) -> bool {
        self.contributing_layers().iter().any(|(_, s)| s.animated())
    }
    pub fn size(&self) -> (u32, u32) {
        self.size
    }
    pub fn render(&self, ms: u64, canvas: &mut Canvas) {
        let (width, height) = self.size;
        canvas.rgb.resize((width * height) as usize, [0; 3]);
        canvas.rgb.fill([0; 3]);
        for (layer, source) in self.contributing_layers() {
            let tr = Transform::new(layer, self.size);
            canvas.scratch.resize((tr.w * tr.h) as usize, [0; 4]);
            canvas.scratch.fill([0; 4]);
            source.paint(
                ms.saturating_mul(layer.tempo as u64) / 100,
                &mut canvas.scratch,
            );
            layer.correction.apply(&mut canvas.scratch);
            for (i, dest) in canvas.rgb.iter_mut().enumerate() {
                let x = (i as u32 % width) as f32 + 0.5;
                let y = (i as u32 / width) as f32 + 0.5;
                let Some(idx) = tr.index(x, y) else { continue };
                let pixel = canvas.scratch[idx];
                let alpha = pixel[3] as u32 * layer.opacity as u32 / 100;
                for (d, s) in dest.iter_mut().zip(pixel) {
                    *d = ((s as u32 * alpha + *d as u32 * (255 - alpha) + 127) / 255) as u8;
                }
            }
        }
    }
}
