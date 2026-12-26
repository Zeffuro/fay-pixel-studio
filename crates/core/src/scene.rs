mod animation;
mod component;
mod transition;

use crate::{Registry, Source};
pub use animation::{Animation, Keyframe};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub use transition::{Transition, TransitionStyle};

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
    #[serde(skip_serializing_if = "Animation::is_empty")]
    pub animation: Animation,
    /// Detached playback snapshots include linked scenes. Project files keep IDs only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<Box<Scene>>,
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
            animation: Default::default(),
            component: None,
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
        self.same_properties(other) && self.component == other.component
    }

    fn same_properties(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.settings == other.settings
            && self.origin == other.origin
            && self.size == other.size
            && self.angle == other.angle
            && self.flip == other.flip
            && self.opacity == other.opacity
            && self.animation == other.animation
            && self.correction == other.correction
            && self.visible == other.visible
            && self.locked == other.locked
            && self.tempo == other.tempo
            && self.crop == other.crop
    }

    pub fn fills_stage(&self, size: (u32, u32)) -> bool {
        self.animation.is_empty()
            && self.origin == [0, 0]
            && self.size.unwrap_or(size) == size
            && self.angle == 0.
            && self.flip == [false; 2]
            && self.crop == [0; 4]
            && self.opacity == 100
            && self.tempo == 100
    }

    pub fn component_id(&self) -> Option<&str> {
        (self.kind == "scene")
            .then(|| self.settings["id"].as_str())
            .flatten()
    }

    pub fn is_visible(&self) -> bool {
        self.visible && self.opacity > 0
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

    fn local_time(&self, ms: u64) -> u64 {
        ms.saturating_mul(u64::from(self.tempo)) / 100
    }

    pub fn motion_at(&self, ms: u64) -> ([i32; 2], f32) {
        let pose = self.animation.at(self.local_time(ms));
        (pose.offset, pose.rotation)
    }

    pub fn contains_at(&self, stage: (u32, u32), x: f32, y: f32, ms: u64) -> bool {
        let (offset, rotation) = self.motion_at(ms);
        Transform::at(self, stage, offset, rotation)
            .index(x, y)
            .is_some()
    }

    fn validate(&self, stage: (u32, u32)) -> Result<()> {
        self.animation.validate()?;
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
    origin: [i32; 2],
    sin: f32,
    cos: f32,
}

impl<'a> Transform<'a> {
    fn new(layer: &'a Layer, stage: (u32, u32)) -> Self {
        Self::at(layer, stage, [0; 2], 0.)
    }

    fn at(layer: &'a Layer, stage: (u32, u32), offset: [i32; 2], rotation: f32) -> Self {
        let angle = layer.angle + rotation;
        let (w, h) = layer.size.unwrap_or(stage);
        // Pixel centers can land exactly on a texel boundary at quarter turns.
        let (sin, cos) = match angle.rem_euclid(360.0) {
            0.0 => (0.0, 1.0),
            90.0 => (1.0, 0.0),
            180.0 => (0.0, -1.0),
            270.0 => (-1.0, 0.0),
            _ => angle.to_radians().sin_cos(),
        };
        Self {
            layer,
            w,
            h,
            origin: std::array::from_fn(|i| layer.origin[i].saturating_add(offset[i])),
            sin,
            cos,
        }
    }
    fn index(&self, x: f32, y: f32) -> Option<usize> {
        let (cx, cy) = (self.w as f32 * 0.5, self.h as f32 * 0.5);
        let (x, y) = (
            x - self.origin[0] as f32 - cx,
            y - self.origin[1] as f32 - cy,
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
    intro: Option<(Transition, Vec<[u8; 3]>)>,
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

    pub fn same_properties(&self, other: &Self) -> bool {
        self.name == other.name
            && self.layers.len() == other.layers.len()
            && self
                .layers
                .iter()
                .zip(&other.layers)
                .all(|(a, b)| a.same_properties(b))
    }

    fn visible_layers(&self) -> impl Iterator<Item = &Layer> {
        self.layers.iter().filter(|l| l.is_visible())
    }

    pub fn prepare(&self, registry: &Registry, size: (u32, u32)) -> Result<PreparedScene> {
        self.prepare_nested(registry, size, 0, &mut (256_usize * 1024 * 1024), &mut 1024)
    }

    fn prepare_nested(
        &self,
        registry: &Registry,
        size: (u32, u32),
        depth: usize,
        remaining: &mut usize,
        count: &mut usize,
    ) -> Result<PreparedScene> {
        validate_size(size)?;
        ensure!(depth < Self::MAX_DEPTH, "Too many scene levels");
        ensure!(self.layers.len() <= Self::MAX_LAYERS, "Too many layers");
        *count = count
            .checked_sub(self.layers.len())
            .context("Too many nested layers")?;
        let mut layers = Vec::new();
        for layer in self.visible_layers() {
            layer.validate(size)?;
            let dims = layer.size.unwrap_or(size);
            let source: Box<dyn Source> = if layer.kind == "scene" {
                let child = layer
                    .component
                    .as_ref()
                    .context("Unresolved scene reference")?;
                Box::new(child.prepare_nested(registry, dims, depth + 1, remaining, count)?)
            } else {
                let source = registry
                    .prepare(&layer.kind, &layer.settings, dims)
                    .with_context(|| self.name.clone())?;
                *remaining = remaining
                    .checked_sub(source.retained_bytes())
                    .context("Prepared sources exceed 256 MiB per scene")?;
                source
            };
            layers.push((layer.clone(), source));
        }
        Ok(PreparedScene {
            size,
            layers,
            intro: None,
        })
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
                || old.component != layer.component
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
                animation: layer.animation.clone(),
                component: old.component.take(),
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
        if self.intro.is_some() || !layer.fills_stage(self.size) {
            return None;
        }
        Some(source.as_ref())
    }

    pub fn loop_duration_ms(&self) -> Option<u64> {
        // The clip samples the transformed scene, so spatial edits keep its period.
        match self.layers.as_slice() {
            [(layer, source)]
                if layer.tempo == 100 && layer.animation.is_empty() && self.intro.is_none() =>
            {
                source.loop_duration_ms()
            }
            _ => None,
        }
    }

    pub fn holds_last_frame(&self) -> bool {
        self.intro.is_some()
            || self.contributing_layers().iter().any(|(layer, source)| {
                source.holds_last_frame()
                    || (!layer.animation.is_empty() && !layer.animation.repeat)
            })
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
                let duration = source
                    .duration_ms()
                    .max(layer.animation.keys.last().map(|k| k.ms))?;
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
        let mut result = Vec::new();
        for (layer, _) in self.contributing_layers() {
            layer.collect_kinds(&mut result);
        }
        result.into_iter()
    }

    pub fn requires_live_input(&self) -> bool {
        self.contributing_layers()
            .iter()
            .any(|(_, s)| s.requires_live_input())
    }
    pub fn animated(&self) -> bool {
        self.intro.is_some()
            || self
                .contributing_layers()
                .iter()
                .any(|(l, s)| !l.animation.is_empty() || s.animated())
    }
    pub fn size(&self) -> (u32, u32) {
        self.size
    }
    pub fn transition_from(&mut self, transition: Transition, frame: Vec<[u8; 3]>) -> Result<()> {
        ensure!(
            frame.len() == (self.size.0 * self.size.1) as usize,
            "Transition frame size mismatch"
        );
        self.intro = transition.active().then_some((transition, frame));
        Ok(())
    }

    pub fn render(&self, ms: u64, canvas: &mut Canvas) {
        let (width, height) = self.size;
        canvas.rgb.resize((width * height) as usize, [0; 3]);
        canvas.rgb.fill([0; 3]);
        self.paint_layers(ms, &mut canvas.scratch, |i, pixel, alpha| {
            for (d, s) in canvas.rgb[i].iter_mut().zip(pixel) {
                *d = ((s as u32 * alpha + *d as u32 * (255 - alpha) + 127) / 255) as u8;
            }
        });
        if let Some((transition, previous)) = &self.intro {
            transition.apply(ms, width, previous, &mut canvas.rgb);
        }
    }

    fn paint_layers(
        &self,
        ms: u64,
        scratch: &mut Vec<[u8; 4]>,
        mut blend: impl FnMut(usize, [u8; 4], u32),
    ) {
        let (width, height) = self.size;
        for (layer, source) in self.contributing_layers() {
            let time = layer.local_time(ms);
            let pose = layer.animation.at(time);
            let tr = Transform::at(layer, self.size, pose.offset, pose.rotation);
            scratch.resize((tr.w * tr.h) as usize, [0; 4]);
            scratch.fill([0; 4]);
            source.paint(time, scratch);
            layer.correction.apply(scratch);
            for i in 0..(width * height) as usize {
                let x = (i as u32 % width) as f32 + 0.5;
                let y = (i as u32 / width) as f32 + 0.5;
                let Some(idx) = tr.index(x, y) else { continue };
                let pixel = pose.recolor(scratch[idx]);
                let alpha = pixel[3] as u32 * layer.opacity as u32 * pose.opacity as u32 / 10_000;
                if alpha != 0 {
                    blend(i, pixel, alpha);
                }
            }
        }
    }
}
