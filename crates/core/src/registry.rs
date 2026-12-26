use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextTile {
    /// Eight columns, bit zero on the left, sixteen rows.
    Glyph([u8; 16]),
    /// An opaque 16 × 16 image in row-major order.
    Image(Box<[[u8; 3]; 256]>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeText {
    pub tiles: Vec<TextTile>,
    pub foreground: [u8; 3],
    pub effect: TextEffect,
    pub speed: u8,
}

impl NativeText {
    pub fn has_images(&self) -> bool {
        self.tiles
            .iter()
            .any(|tile| matches!(tile, TextTile::Image(_)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextEffect {
    Fixed,
    Left,
    Right,
    Blink,
    Breathe,
    Snow,
    Laser,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelProgram {
    Clock { style: u8, hour24: bool, date: bool },
    Score { home: u8, away: u8 },
    Stopwatch,
    Rhythm { style: u8, levels: [u8; 11] },
    RhythmFrame { style: u8, frame: u8 },
}

pub trait Source: Send + Sync {
    /// Paint straight-alpha RGBA into a cleared, row-major layer of the prepared size.
    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]);
    fn duration_ms(&self) -> Option<u64> {
        None
    }
    /// A live source may need a full pass when entering a playlist cue.
    fn begin_cue(&mut self) -> Option<u64> {
        None
    }
    /// Only sources that repeat indefinitely can be sent as a looping device clip.
    fn loop_duration_ms(&self) -> Option<u64> {
        None
    }
    /// A finite sequence must hold its final image while the next file arrives.
    fn holds_last_frame(&self) -> bool {
        false
    }
    fn native_text(&self) -> Option<&NativeText> {
        None
    }
    fn panel_program(&self) -> Option<PanelProgram> {
        None
    }
    fn animated(&self) -> bool {
        true
    }
    fn requires_live_input(&self) -> bool {
        false
    }
    fn smooth_frames(&self) -> bool {
        false
    }
    /// True only when every pixel has full alpha at every playback time.
    fn always_opaque(&self) -> bool {
        false
    }
    /// Heap storage kept by this source for the lifetime of the prepared scene.
    fn retained_bytes(&self) -> usize {
        0
    }
}

pub struct StillImage(pub Vec<[u8; 4]>);

impl Source for StillImage {
    fn paint(&self, _: u64, pixels: &mut [[u8; 4]]) {
        pixels.copy_from_slice(&self.0);
    }

    fn animated(&self) -> bool {
        false
    }

    fn retained_bytes(&self) -> usize {
        self.0.capacity() * size_of::<[u8; 4]>()
    }
}

pub type Label = &'static str;
pub type Prepare = fn(&Value, (u32, u32)) -> Result<Box<dyn Source>>;

#[derive(Clone, Copy)]
pub enum Control {
    File,
    Color,
    Text,
    Toggle,
    Number(i64, i64),
    Indexed(&'static [Label]),
    Numbered(usize, &'static [Label]),
    Choice(&'static [(&'static str, Label)]),
}

pub struct Field {
    pub key: &'static str,
    pub title: Label,
    pub kind: Control,
}

pub struct Descriptor {
    pub id: &'static str,
    pub title: Label,
    pub defaults: Value,
    pub fields: Vec<Field>,
    pub prepare: Prepare,
}

type SourceFactory = dyn Fn(&Value, (u32, u32)) -> Result<Box<dyn Source>> + Send + Sync;
type DynamicSource = fn(&crate::Variables, &Value, (u32, u32)) -> Result<Box<dyn Source>>;

struct Dynamic {
    enabled: fn(&Value) -> bool,
    prepare: DynamicSource,
}

#[derive(Default)]
pub struct Registry {
    pub variables: crate::Variables,
    dynamic: BTreeMap<Label, Dynamic>,
    descriptors: BTreeMap<&'static str, Descriptor>,
    live: BTreeSet<&'static str>,
    factories: BTreeMap<&'static str, Box<SourceFactory>>,
}

impl Registry {
    pub fn bind_private(
        &mut self,
        id: &'static str,
        factory: impl Fn(&Value, (u32, u32)) -> Result<Box<dyn Source>> + Send + Sync + 'static,
    ) -> Result<()> {
        self.check_id(id)?;
        self.factories.insert(id, Box::new(factory));
        Ok(())
    }

    pub fn add_live(&mut self, desc: Descriptor) -> Result<()> {
        let id = desc.id;
        self.add(desc)?;
        self.live.insert(id);
        Ok(())
    }

    pub fn is_live(&self, id: &str) -> bool {
        self.live.contains(id)
    }

    pub fn is_live_layer(&self, layer: &crate::Layer) -> bool {
        self.is_live(&layer.kind)
            || self
                .dynamic
                .get(layer.kind.as_str())
                .is_some_and(|d| (d.enabled)(&layer.settings))
    }

    pub fn bind_dynamic(
        &mut self,
        desc: Descriptor,
        enabled: fn(&Value) -> bool,
        prepare: DynamicSource,
    ) -> Result<()> {
        let id = desc.id;
        self.add(desc)?;
        self.dynamic.insert(id, Dynamic { enabled, prepare });
        Ok(())
    }

    pub fn bind_live(
        &mut self,
        desc: Descriptor,
        factory: impl Fn(&Value, (u32, u32)) -> Result<Box<dyn Source>> + Send + Sync + 'static,
    ) -> Result<()> {
        let id = desc.id;
        self.add_live(desc)?;
        self.factories.insert(id, Box::new(factory));
        Ok(())
    }

    pub fn prepare(&self, id: &str, settings: &Value, size: (u32, u32)) -> Result<Box<dyn Source>> {
        if let Some(dynamic) = self.dynamic.get(id)
            && (dynamic.enabled)(settings)
        {
            return (dynamic.prepare)(&self.variables, settings, size);
        }
        if let Some(factory) = self.factories.get(id) {
            return factory(settings, size);
        }
        let desc = self
            .get(id)
            .with_context(|| format!("Missing plugin: {id}"))?;
        (desc.prepare)(settings, size)
    }

    fn check_id(&self, id: &str) -> Result<()> {
        ensure!(
            !id.is_empty()
                && !self.descriptors.contains_key(id)
                && !self.factories.contains_key(id),
            "Invalid or duplicate source ID: {id}"
        );
        Ok(())
    }

    pub fn add(&mut self, desc: Descriptor) -> Result<()> {
        self.check_id(desc.id)?;
        self.descriptors.insert(desc.id, desc);
        Ok(())
    }
    pub fn get(&self, id: &str) -> Option<&Descriptor> {
        self.descriptors.get(id)
    }
    pub fn source_ids(&self) -> impl Iterator<Item = &'static str> {
        self.descriptors
            .keys()
            .chain(self.factories.keys())
            .copied()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Descriptor> {
        self.descriptors.values()
    }
}
