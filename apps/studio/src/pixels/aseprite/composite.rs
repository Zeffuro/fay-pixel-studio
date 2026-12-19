use super::{Clip, Color, Frame, Imported, Layer, MAX_LAYERS, Stack};
use anyhow::{Context, Result, ensure};

pub(super) struct Item {
    pub depth: usize,
    pub image: Option<usize>,
    pub name: String,
    pub visible: bool,
    pub opacity: u8,
    pub blend: u16,
}

pub(super) fn scale(value: u8, opacity: u8) -> u8 {
    ((u16::from(value) * u16::from(opacity) + 127) / 255) as u8
}

fn channel(mode: u16, b: i32, s: i32) -> i32 {
    let multiply = |x: i32, y: i32| (x * y + 127) / 255;
    let screen = |x: i32, y: i32| x + y - multiply(x, y);
    let hard_light = |x: i32, y: i32| {
        if y < 128 {
            multiply(x, y * 2)
        } else {
            screen(x, y * 2 - 255)
        }
    };
    let divide = |x: i32, y: i32| {
        if x == 0 {
            0
        } else if x >= y {
            255
        } else {
            (x * 255 + y / 2) / y
        }
    };
    match mode {
        1 => multiply(b, s),
        2 => screen(b, s),
        3 => hard_light(s, b),
        4 => b.min(s),
        5 => b.max(s),
        6 => divide(b, 255 - s),
        7 => 255 - divide(255 - b, s),
        8 => hard_light(b, s),
        9 => {
            let b = f64::from(b) / 255.;
            let s = f64::from(s) / 255.;
            let d = if b <= 0.25 {
                ((16. * b - 12.) * b + 4.) * b
            } else {
                b.sqrt()
            };
            let delta = if s <= 0.5 { b * (1. - b) } else { d - b };
            ((b + (2. * s - 1.) * delta) * 255.).round() as i32
        }
        10 => (b - s).abs(),
        11 => b + s - 2 * multiply(b, s),
        16 => (b + s).min(255),
        17 => (b - s).max(0),
        18 => divide(b, s),
        _ => unreachable!(),
    }
}

fn over(below: Color, above: Color, opacity: u8, mode: u16) -> Color {
    let alpha = scale(above[3], opacity);
    let overlap = scale(below[3], alpha);
    let total = alpha + (below[3] - overlap);
    if alpha == 0 {
        return below;
    }
    let mut result = [0, 0, 0, total];
    for i in 0..3 {
        let b = i32::from(below[i]);
        let s = i32::from(above[i]);
        let paint = |value| b + (value - b) * i32::from(alpha) / i32::from(total);
        let normal = paint(s);
        result[i] = if mode == 0 || below[3] == 0 {
            normal
        } else {
            // Aseprite interpolates twice over translucent backdrops, rounding each signed step.
            let blended = paint(channel(mode, b, s));
            let mix = |start: i32, weight: u8| {
                let v = (blended - start) * i32::from(weight) + 128;
                start + ((v + (v >> 8)) >> 8)
            };
            mix(mix(normal, below[3]), overlap)
        } as u8;
    }
    result
}

fn subtree(items: &[Item]) -> (&[Item], &[Item]) {
    let end = 1 + items[1..]
        .iter()
        .take_while(|i| i.depth > items[0].depth)
        .count();
    items.split_at(end)
}

fn render(mut items: &[Item], layers: &[Layer], index: usize, ms: u32) -> Frame {
    let mut output = Frame {
        ms,
        ..Frame::default()
    };
    while !items.is_empty() {
        let (tree, rest) = subtree(items);
        items = rest;
        let item = &tree[0];
        if !item.visible || item.opacity == 0 {
            continue;
        }
        let group;
        let (frame, opacity) = if let Some(id) = item.image {
            let layer = &layers[id];
            (
                &layer.clip.frames[index],
                scale(layer.cel_opacities[index], item.opacity),
            )
        } else {
            group = render(&tree[1..], layers, index, ms);
            (&group, item.opacity)
        };
        for (&pos, &color) in &frame.pixels {
            let below = output.pixels.get(&pos).copied().unwrap_or_default();
            let pixel = over(below, color, opacity, item.blend);
            if pixel[3] > 0 {
                output.pixels.insert(pos, pixel);
            }
        }
    }
    output
}

impl Stack {
    fn composites(&self, mut remaining: usize) -> Result<Vec<(usize, usize, Imported)>> {
        let mut merged = Vec::new();
        let base = &self.layers[0].clip;
        let mut add = |items: &[Item], name: &str, opacity: u8| -> Result<()> {
            let mut ids = items.iter().filter_map(|item| item.image);
            let Some(first) = ids.next() else {
                return Ok(());
            };
            let last = ids.next_back().unwrap_or(first);
            ensure!(
                self.layers.len() + merged.len() < MAX_LAYERS,
                "Too many layers to retain Aseprite blend sources"
            );
            let mut clip = Clip {
                width: base.width,
                height: base.height,
                frames: Vec::new(),
            };
            for (index, frame) in base.frames.iter().enumerate() {
                let rendered = render(items, &self.layers, index, frame.ms);
                remaining = remaining
                    .checked_sub(rendered.pixels.len())
                    .context("Too many pixels to retain Aseprite blend sources")?;
                clip.frames.push(rendered);
            }
            let name = format!("[Merged] {name}").chars().take(128).collect();
            merged.push((first, last, (name, true, opacity, clip)));
            Ok(())
        };

        // A root blend depends on everything beneath it. Isolated groups only need their own children.
        let mut items = self.items.as_slice();
        if let Some(last) = items
            .iter()
            .rposition(|i| i.depth == 0 && i.visible && i.blend != 0)
        {
            let (_, rest) = subtree(&items[last..]);
            add(&items[..items.len() - rest.len()], &items[last].name, 255)?;
            items = rest;
        }
        while !items.is_empty() {
            let (tree, rest) = subtree(items);
            items = rest;
            if tree
                .iter()
                .any(|i| i.visible && (i.blend != 0 || (i.image.is_none() && i.opacity != 255)))
            {
                add(&tree[1..], &tree[0].name, tree[0].opacity)?;
            }
        }
        Ok(merged)
    }

    pub(super) fn finish(self, remaining: usize) -> Result<Vec<Imported>> {
        let merged = self.composites(remaining)?;
        let mut result = Vec::new();
        for mut layer in self.layers {
            for (frame, opacity) in layer.clip.frames.iter_mut().zip(layer.cel_opacities) {
                if opacity != 255 {
                    for rgba in frame.pixels.values_mut() {
                        rgba[3] = scale(rgba[3], opacity);
                    }
                }
            }
            result.push((layer.name, layer.visible, layer.opacity, layer.clip));
        }
        for (first, last, composite) in merged.into_iter().rev() {
            for source in &mut result[first..=last] {
                source.1 = false;
            }
            result.insert(last + 1, composite);
        }
        Ok(result)
    }
}
