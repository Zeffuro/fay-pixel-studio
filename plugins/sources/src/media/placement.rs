use super::{Fit, contain, decode, frame_limit, prepare_cancellable, read_media};
use anyhow::{Context, Result, ensure};
use pixel_core::Layer;
use serde_json::Value;

#[derive(Debug)]
pub struct ImagePlacement {
    size: Option<(u32, u32)>,
    origin: [i32; 2],
    trim: bool,
    stretch: bool,
}

impl ImagePlacement {
    pub fn apply(self, layer: &mut Layer) {
        layer.origin = self.origin;
        layer.size = self.size;
        if self.trim {
            layer.settings["trim"] = true.into();
        }
        if self.stretch {
            layer.settings["fit"] = "stretch".into();
        }
    }
}

struct Bounds {
    image: (u32, u32),
    content: Option<[u32; 4]>,
}

fn bounds(bytes: &[u8], size: (u32, u32), cancelled: impl Fn() -> bool) -> Result<Bounds> {
    let limit = frame_limit(size)?;
    let mut image = None;
    let [mut left, mut top, mut right, mut bottom] = [u32::MAX, u32::MAX, 0, 0];
    // A single rectangle for the whole animation preserves motion between frames.
    for (i, frame) in decode(bytes)?.enumerate() {
        ensure!(!cancelled(), "Import cancelled");
        ensure!(
            i < limit,
            "Animation exceeds 1200 frames or 64 MiB of prepared pixels"
        );
        let frame = frame?;
        let (w, h) = frame.buffer().dimensions();
        image = Some((w, h));
        for (y, row) in frame
            .buffer()
            .as_raw()
            .chunks_exact(w as usize * 4)
            .enumerate()
        {
            let pixels = row.as_chunks::<4>().0;
            let Some(first) = pixels.iter().position(|pixel| pixel[3] != 0) else {
                continue;
            };
            let last = pixels.iter().rposition(|pixel| pixel[3] != 0).unwrap();
            left = left.min(first as u32);
            right = right.max(last as u32 + 1);
            top = top.min(y as u32);
            bottom = bottom.max(y as u32 + 1);
        }
        if [left, top, right, bottom] == [0, 0, w, h] {
            return Ok(Bounds {
                image: (w, h),
                content: None,
            });
        }
    }
    let image = image.context("Media contains no frames")?;
    let content = (right > left).then(|| [left, top, right - left, bottom - top]);
    Ok(Bounds { image, content })
}

pub(super) fn trim(
    bytes: &[u8],
    settings: &Value,
    size: (u32, u32),
    cancelled: impl Fn() -> bool,
) -> Result<Option<[u32; 4]>> {
    if settings["trim"] == true {
        return Ok(bounds(bytes, size, cancelled)?.content);
    }
    Ok(None)
}

pub fn import_image(
    path: &str,
    stage: (u32, u32),
    cancelled: impl Fn() -> bool,
) -> Result<(Vec<u8>, ImagePlacement)> {
    let bytes = read_media(path)?;
    let Bounds { image, content } = bounds(&bytes, stage, &cancelled)?;
    let [x, y, w, h] = content.unwrap_or([0, 0, image.0, image.1]);
    let scaled = contain(image, stage);
    let axis = |pos, length, source, fitted: u32, panel: u32| {
        let snap = |p: u32| {
            (f64::from(p) * f64::from(fitted) / f64::from(source)).round_ties_even() as u32
        };
        let start = snap(pos).min(fitted - 1);
        (
            ((panel - fitted) / 2 + start) as i32,
            (snap(pos + length) - start).max(1),
        )
    };
    let (left, width) = axis(x, w, image.0, scaled.0, stage.0);
    let (top, height) = axis(y, h, image.1, scaled.1, stage.1);
    let size = (width, height);
    // Fitting a second time can drop a column when the first fit rounded down.
    let stretch = contain((w, h), size) != size;
    let fit = if stretch { Fit::Stretch } else { Fit::Contain };
    prepare_cancellable(decode(&bytes)?, size, fit, false, content, &cancelled)?;
    ensure!(!cancelled(), "Import cancelled");
    let placement = ImagePlacement {
        size: (size != stage).then_some(size),
        origin: [left, top],
        trim: content.is_some(),
        stretch,
    };
    Ok((bytes, placement))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    #[test]
    fn transparent_images_keep_valid_bounds_and_even_faint_edges_are_preserved() -> Result<()> {
        let stage = (64, 16);
        let mut image = RgbaImage::new(64, 16);
        let measure = |image: &RgbaImage| -> Result<_> {
            let mut cursor = Cursor::new(Vec::new());
            image.write_to(&mut cursor, ImageFormat::Png)?;
            Ok(bounds(cursor.get_ref(), stage, || false)?.content)
        };
        assert_eq!(measure(&image)?, None);
        image.put_pixel(24, 0, Rgba([255, 0, 0, 1]));
        image.put_pixel(39, 15, Rgba([0, 0, 0, 255]));
        assert_eq!(measure(&image)?, Some([24, 0, 16, 16]));
        Ok(())
    }
}
