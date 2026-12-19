use super::{Clip, Drawing};
use anyhow::Result;
use pixel_core::{Control, Descriptor, Source};
use serde_json::{Value, json};
use std::ops::Range;

pub(crate) fn descriptor() -> Descriptor {
    Descriptor {
        id: "pixel-art",
        title: "sources-pixel-art",
        defaults: json!({"clip": null, "repeat": true}),
        fields: vec![crate::field("repeat", "sources-repeat", Control::Toggle)],
        prepare,
    }
}

struct Block {
    x: Range<usize>,
    y: Range<usize>,
    rgba: [u8; 4],
}

struct PaintFrame {
    end_ms: u64,
    blocks: Vec<Block>,
}

struct Art {
    width: usize,
    height: usize,
    frames: Vec<PaintFrame>,
    repeat: bool,
}

// Destination pixel centers inside this source pixel's half-open interval.
fn nearest(position: u32, input: u32, output: u32) -> Range<usize> {
    let edge = |i: u32| (2 * i * output).saturating_sub(input).div_ceil(2 * input) as usize;
    edge(position)..edge(position + 1)
}

fn prepare(settings: &Value, size: (u32, u32)) -> Result<Box<dyn Source>> {
    pixel_core::validate_size(size)?;
    let (width, height) = size;
    let clip = match &settings["clip"] {
        Value::Null => Clip::blank(width, height),
        value => Drawing::decode(value)?.flatten(),
    };
    let mut end_ms = 0;
    let mut frames = Vec::with_capacity(clip.frames.len());
    for frame in clip.frames {
        end_ms += u64::from(frame.ms);
        let mut blocks = Vec::with_capacity(frame.pixels.len());
        for (p, rgba) in frame.pixels {
            let x = nearest(p % clip.width, clip.width, width);
            let y = nearest(p / clip.width, clip.height, height);
            if !x.is_empty() && !y.is_empty() {
                blocks.push(Block { x, y, rgba });
            }
        }
        frames.push(PaintFrame { end_ms, blocks });
    }
    Ok(Box::new(Art {
        width: width as usize,
        height: height as usize,
        frames,
        repeat: settings["repeat"].as_bool().unwrap_or(true),
    }))
}

impl Source for Art {
    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        pixels.fill([0; 4]);
        if pixels.len() != self.width * self.height {
            return;
        }
        let duration = self.frames.last().unwrap().end_ms;
        let time = if self.repeat {
            ms % duration
        } else {
            ms.min(duration - 1)
        };
        let index = self.frames.partition_point(|frame| frame.end_ms <= time);
        for block in &self.frames[index].blocks {
            for y in block.y.clone() {
                let offset = y * self.width;
                pixels[offset + block.x.start..offset + block.x.end].fill(block.rgba);
            }
        }
    }

    fn animated(&self) -> bool {
        self.frames.len() > 1
    }

    fn duration_ms(&self) -> Option<u64> {
        self.animated().then(|| self.frames.last().unwrap().end_ms)
    }

    fn loop_duration_ms(&self) -> Option<u64> {
        self.duration_ms().filter(|_| self.repeat)
    }

    fn retained_bytes(&self) -> usize {
        self.frames.capacity() * size_of::<PaintFrame>()
            + self
                .frames
                .iter()
                .map(|f| f.blocks.capacity() * size_of::<Block>())
                .sum::<usize>()
    }
}
