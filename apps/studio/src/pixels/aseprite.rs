use anyhow::{Context, Result, bail, ensure};
use flate2::{Decompress, FlushDecompress, Status};
use pixel_sources::art::{Clip, Frame, MAX_FRAMES, MAX_LAYERS, MAX_PIXELS, MAX_SIDE};
use std::rc::Rc;

mod composite;

type Color = [u8; 4];
type Palette = [Option<Color>; 256];
type Imported = (String, bool, u8, Clip);

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, size: usize) -> Result<&'a [u8]> {
        let (head, tail) = self
            .0
            .split_at_checked(size)
            .context("Truncated Aseprite data")?;
        self.0 = tail;
        Ok(head)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn word(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into()?))
    }

    fn size(&mut self) -> Result<usize> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?) as usize)
    }

    fn block(&mut self) -> Result<Reader<'a>> {
        let len = self
            .size()?
            .checked_sub(4)
            .context("Invalid Aseprite block length")?;
        Ok(Reader(self.take(len)?))
    }

    fn string(&mut self) -> Result<&'a str> {
        let len = self.word()? as usize;
        Ok(std::str::from_utf8(self.take(len)?)?)
    }
}

fn palette(chunk: &mut Reader<'_>, colors: &mut Palette) -> Result<()> {
    let count = chunk.size()?;
    let first = chunk.size()?;
    let last = chunk.size()?;
    ensure!(
        first <= last && last < count && count <= 256,
        "Invalid indexed palette range"
    );
    colors[count..].fill(None);
    chunk.take(8)?;
    for slot in &mut colors[first..=last] {
        let flags = chunk.word()?;
        *slot = Some(chunk.take(4)?.try_into()?);
        if flags & 1 != 0 {
            chunk.string()?;
        }
    }
    Ok(())
}

fn old_palette(chunk: &mut Reader<'_>, colors: &mut Palette, six_bit: bool) -> Result<()> {
    let mut index = 0;
    for _ in 0..chunk.word()? {
        index += chunk.byte()? as usize;
        let count = match chunk.byte()? {
            0 => 256,
            n => n as usize,
        };
        ensure!(index + count <= 256, "Invalid legacy palette range");
        for slot in &mut colors[index..index + count] {
            let mut rgb: [u8; 3] = chunk.take(3)?.try_into()?;
            if six_bit {
                for channel in &mut rgb {
                    ensure!(*channel <= 63, "Invalid 6-bit palette entry");
                    *channel = (*channel << 2) | (*channel >> 4);
                }
            }
            *slot = Some([rgb[0], rgb[1], rgb[2], 255]);
        }
        index += count;
    }
    Ok(())
}

struct Layer {
    name: String,
    visible: bool,
    background: bool,
    opacity: u8,
    cel_opacities: Vec<u8>,
    images: Vec<Option<Rc<Image>>>,
    clip: Clip,
}

#[derive(Default)]
struct Stack {
    groups: Vec<(String, bool)>,
    items: Vec<composite::Item>,
    layers: Vec<Layer>,
}

impl Stack {
    fn read(
        &mut self,
        chunk: &mut Reader<'_>,
        width: u32,
        height: u32,
        header: usize,
        stride: usize,
    ) -> Result<()> {
        ensure!(
            self.items.len() < MAX_LAYERS * 2,
            "Too many Aseprite layers and groups"
        );
        let flags = chunk.word()?;
        ensure!(flags & 64 == 0, "Aseprite reference layers are unsupported");
        let kind = chunk.word()?;
        ensure!(kind <= 1, "Unsupported Aseprite layer type {kind}");
        let depth = usize::from(chunk.word()?);
        ensure!(depth <= self.groups.len(), "Missing Aseprite parent group");
        self.groups.truncate(depth);
        chunk.take(4)?;
        let blend = chunk.word()?;
        let opacity = chunk.byte()?;
        chunk.take(3)?;
        let name: String = chunk.string()?.chars().take(128).collect();
        let visible = flags & 1 != 0 && self.groups.last().is_none_or(|group| group.1);
        let modifiers = (kind == 0 || header & 2 != 0) && flags & 8 == 0;
        let blend = if modifiers { blend } else { 0 };
        let opacity = if modifiers && header & 1 != 0 {
            opacity
        } else {
            255
        };
        ensure!(
            matches!(blend, 0..=11 | 16..=18),
            "Unsupported Aseprite blend mode {blend}"
        );
        ensure!(
            stride == 4 || (blend == 0 && (kind == 0 || opacity == 255)),
            "Aseprite blend modes and group opacity require an RGB sprite"
        );
        self.items.push(composite::Item {
            depth: if header & 2 != 0 { depth } else { 0 },
            image: (kind == 0).then_some(self.layers.len()),
            name: name.clone(),
            visible,
            opacity,
            blend,
        });
        if kind == 1 {
            self.groups.push((name, visible));
            return Ok(());
        }
        ensure!(
            self.layers.len() < MAX_LAYERS,
            "Too many Aseprite image layers"
        );
        let mut path = self.groups.iter().map(|g| g.0.as_str()).collect::<Vec<_>>();
        path.push(&name);
        let path = path.join("/");
        let name = if path.chars().count() > 128 {
            name
        } else {
            path
        };
        self.layers.push(Layer {
            name,
            visible,
            background: flags & 8 != 0,
            opacity,
            cel_opacities: Vec::new(),
            images: Vec::new(),
            clip: Clip {
                width,
                height,
                frames: Vec::new(),
            },
        });
        Ok(())
    }
}

struct Image {
    width: usize,
    bytes: Vec<u8>,
}

struct Cel {
    x: i32,
    y: i32,
    opacity: u8,
    image: Rc<Image>,
}

struct Budget {
    source_pixels: usize,
    samples: usize,
    painted: usize,
    chunks: usize,
}

fn image(
    chunk: &mut Reader<'_>,
    stride: usize,
    compressed: bool,
    budget: &mut Budget,
) -> Result<Image> {
    let width = chunk.word()? as usize;
    let height = chunk.word()? as usize;
    ensure!(width > 0 && height > 0, "Invalid Aseprite cel size");
    let count = width * height;
    budget.source_pixels = budget
        .source_pixels
        .checked_sub(count)
        .context("Aseprite cel data too large")?;
    let expected = count * stride;
    let bytes = if compressed {
        let mut bytes = vec![0; expected + 1];
        let mut decoder = Decompress::new(true);
        let status = decoder.decompress(chunk.0, &mut bytes, FlushDecompress::Finish)?;
        ensure!(
            status == Status::StreamEnd
                && decoder.total_out() == expected as u64
                && decoder.total_in() == chunk.0.len() as u64,
            "Invalid compressed Aseprite cel"
        );
        bytes.truncate(expected);
        bytes
    } else {
        ensure!(chunk.0.len() == expected, "Invalid raw Aseprite cel length");
        chunk.0.to_vec()
    };
    Ok(Image { width, bytes })
}

impl Cel {
    fn read(
        chunk: &mut Reader<'_>,
        layer: &Layer,
        stride: usize,
        budget: &mut Budget,
    ) -> Result<Self> {
        let x = chunk.word()? as i16 as i32;
        let y = chunk.word()? as i16 as i32;
        let opacity = chunk.byte()?;
        let kind = chunk.word()?;
        ensure!(chunk.word()? == 0, "Aseprite cel Z offsets are unsupported");
        chunk.take(5)?;
        let image = match kind {
            0 | 2 => Rc::new(image(chunk, stride, kind == 2, budget)?),
            1 => {
                let frame = chunk.word()? as usize;
                layer
                    .images
                    .get(frame)
                    .and_then(Option::as_ref)
                    .context("Aseprite cel must link to an earlier image in the same layer")?
                    .clone()
            }
            _ => bail!("Unsupported Aseprite cel type {kind}"),
        };
        Ok(Self {
            x,
            y,
            opacity,
            image,
        })
    }

    fn paint(
        &self,
        frame: &mut Frame,
        layer: &Layer,
        sprite: &Sprite,
        budget: &mut Budget,
    ) -> Result<()> {
        let pixels = self.image.bytes.chunks_exact(sprite.stride);
        budget.samples = budget
            .samples
            .checked_sub(pixels.len())
            .context("Too many Aseprite cel samples")?;
        for (i, raw) in pixels.enumerate() {
            let x = self.x + (i % self.image.width) as i32;
            let y = self.y + (i / self.image.width) as i32;
            if x < 0 || y < 0 || x >= layer.clip.width as i32 || y >= layer.clip.height as i32 {
                continue;
            }
            let rgba = match *raw {
                [r, g, b, a] => [r, g, b, a],
                [v, a] => [v, v, v, a],
                [index] if index == sprite.transparent && !layer.background => continue,
                [index] => {
                    sprite.colors[index as usize].context("Undefined Aseprite palette entry")?
                }
                _ => unreachable!(),
            };
            if composite::scale(rgba[3], self.opacity) == 0 {
                continue;
            }
            budget.painted = budget
                .painted
                .checked_sub(1)
                .context("Too many Aseprite pixels")?;
            frame
                .pixels
                .insert(y as u32 * layer.clip.width + x as u32, rgba);
        }
        Ok(())
    }
}

struct Sprite {
    stride: usize,
    transparent: u8,
    colors: Palette,
    modern_palette: bool,
}

pub(super) fn decode(bytes: &[u8]) -> Result<Vec<Imported>> {
    ensure!(
        bytes.len() <= 16 * 1024 * 1024,
        "Aseprite file exceeds 16 MiB"
    );
    let mut file = Reader(bytes);
    let mut header = Reader(file.take(128)?);
    ensure!(
        header.size()? == bytes.len() && header.word()? == 0xa5e0,
        "Invalid Aseprite file"
    );
    let count = header.word()? as usize;
    let width = u32::from(header.word()?);
    let height = u32::from(header.word()?);
    ensure!(
        (1..=MAX_FRAMES).contains(&count),
        "Invalid Aseprite frame count"
    );
    ensure!(
        (1..=MAX_SIDE).contains(&width) && (1..=MAX_SIDE).contains(&height),
        "Invalid Aseprite size"
    );
    let stride = match header.word()? {
        8 => 1,
        16 => 2,
        32 => 4,
        depth => bail!("Unsupported Aseprite color depth {depth}"),
    };
    let flags = header.size()?;
    let default_ms = header.word()?;
    header.take(8)?;
    let mut sprite = Sprite {
        stride,
        transparent: header.byte()?,
        colors: [None; 256],
        modern_palette: false,
    };
    let mut budget = Budget {
        source_pixels: 8 * 1024 * 1024,
        samples: 32 * 1024 * 1024,
        painted: MAX_PIXELS,
        chunks: 65536,
    };
    let mut stack = Stack::default();
    for index in 0..count {
        let mut frame = file.block()?;
        ensure!(frame.word()? == 0xf1fa, "Invalid Aseprite frame");
        let old_count = frame.word()? as usize;
        let ms = match frame.word()? {
            0 => default_ms,
            ms => ms,
        };
        let ms = u32::from(ms).clamp(50, 30_000);
        frame.take(2)?;
        let chunks = match frame.size()? {
            0 => old_count,
            n => n,
        };
        budget.chunks = budget
            .chunks
            .checked_sub(chunks)
            .context("Too many Aseprite chunks")?;
        let mut cels: [Option<Cel>; MAX_LAYERS] = Default::default();
        for _ in 0..chunks {
            let mut chunk = frame.block()?;
            match chunk.word()? {
                0x2004 => {
                    ensure!(index == 0, "Expected Aseprite layers in the first frame");
                    stack.read(&mut chunk, width, height, flags, stride)?;
                }
                0x2005 => {
                    let target = stack
                        .items
                        .get(usize::from(chunk.word()?))
                        .context("Unknown Aseprite layer")?
                        .image
                        .context("Aseprite groups cannot contain cels")?;
                    let layer = &stack.layers[target];
                    ensure!(cels[target].is_none(), "Duplicate Aseprite cel");
                    cels[target] = Some(Cel::read(&mut chunk, layer, stride, &mut budget)?);
                }
                0x2019 if stride == 1 => {
                    palette(&mut chunk, &mut sprite.colors)?;
                    sprite.modern_palette = true;
                }
                kind @ (0x0004 | 0x0011) if stride == 1 && !sprite.modern_palette => {
                    old_palette(&mut chunk, &mut sprite.colors, kind == 0x0011)?;
                }
                _ => {}
            }
        }
        ensure!(
            frame.0.is_empty() && !stack.layers.is_empty(),
            "Invalid Aseprite frame contents"
        );
        // Resolve indices after processing all palette changes for this frame.
        for (layer, cel) in stack.layers.iter_mut().zip(cels) {
            let mut output = Frame {
                ms,
                ..Frame::default()
            };
            layer
                .cel_opacities
                .push(cel.as_ref().map_or(255, |c| c.opacity));
            if let Some(cel) = cel {
                cel.paint(&mut output, layer, &sprite, &mut budget)?;
                layer.images.push(Some(cel.image));
            } else {
                layer.images.push(None);
            }
            layer.clip.frames.push(output);
        }
    }
    ensure!(file.0.is_empty(), "Trailing Aseprite frame data");
    stack.finish(budget.painted)
}

#[cfg(test)]
mod tests;
