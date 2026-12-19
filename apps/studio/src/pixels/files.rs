use super::*;
use anyhow::{Result, ensure};
use image::{
    Delay, Rgba, RgbaImage,
    codecs::gif::{GifEncoder, Repeat},
};
use std::{io::Read, path::Path};

fn bitmap(clip: &Clip, frame: &Frame) -> RgbaImage {
    let mut image = RgbaImage::new(clip.width, clip.height);
    for (&p, &rgba) in &frame.pixels {
        image.put_pixel(p % clip.width, p / clip.width, Rgba(rgba));
    }
    image
}

pub(super) fn export(drawing: &Drawing, index: usize, ext: &str) -> Result<Vec<u8>> {
    if ext == "pixelart" {
        let bytes = serde_json::to_vec(&drawing.encode())?;
        ensure!(bytes.len() <= 8 * 1024 * 1024, "Sprite exceeds 8 MiB");
        return Ok(bytes);
    }
    let clip = &drawing.layers[0].3;
    let mut bytes = Vec::new();
    match ext {
        "gif" => {
            ensure!(
                u64::from(clip.width) * u64::from(clip.height) * clip.frames.len() as u64
                    <= 32 * 1024 * 1024,
                "GIF exceeds 32 megapixels"
            );
            let mut gif = GifEncoder::new(&mut bytes);
            gif.set_repeat(Repeat::Infinite)?;
            // Round cumulative time to GIF ticks so short frames don't accumulate drift.
            let mut carry = 5;
            for index in 0..clip.frames.len() {
                let frame = drawing.composite(index);
                let elapsed = frame.ms + carry;
                carry = elapsed % 10;
                let mut image = bitmap(clip, &frame);
                for pixel in image.pixels_mut() {
                    if pixel[3] >= 128 {
                        pixel[3] = 255;
                    } else {
                        *pixel = Rgba([0; 4]);
                    }
                }
                gif.encode_frame(image::Frame::from_parts(
                    image,
                    0,
                    0,
                    Delay::from_numer_denom_ms(elapsed - carry, 1),
                ))?;
            }
        }
        "png" => bitmap(clip, &drawing.composite(index)).write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )?,
        _ => anyhow::bail!("Unsupported export type"),
    }
    Ok(bytes)
}

pub(super) fn load(path: &Path) -> Result<Drawing> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let ase = matches!(ext.as_str(), "ase" | "aseprite");
    let limit = if ase { 16 } else { 8 };
    let max = limit * 1024 * 1024;
    let mut bytes = Vec::new();
    ensure!(std::fs::metadata(path)?.is_file(), "Expected a sprite file");
    let file = std::fs::File::open(path)?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "Expected a sprite file");
    ensure!(metadata.len() <= max, "Sprite exceeds {limit} MiB");
    file.take(max + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= max, "Sprite exceeds {limit} MiB");
    if ase {
        Ok(Drawing {
            layers: aseprite::decode(&bytes)?,
        })
    } else {
        Drawing::decode(&serde_json::from_slice(&bytes)?)
    }
}

impl Draft {
    pub(super) fn crop(&self, area: Bounds) -> Drawing {
        let layers = self
            .drawing
            .layers
            .iter()
            .map(|(name, visible, opacity, clip)| {
                (name.clone(), *visible, *opacity, clip.crop(area))
            })
            .collect();
        Drawing { layers }
    }
}

impl Editor {
    pub(super) fn files(&mut self, ui: &mut Ui, lang: &I18n) {
        ui.horizontal_wrapped(|ui| {
            if ui.button(lang.t("art-open")).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Pixel art", &["pixelart", "ase", "aseprite"])
                    .pick_file()
            {
                match load(&path) {
                    Ok(clip) => {
                        self.checkpoint();
                        self.draft = Draft::new(clip);
                    }
                    Err(e) => self.error = e.to_string(),
                }
            }
            ui.separator();
            ui.weak(lang.t(if self.draft.selection.is_some() {
                "art-export-area"
            } else {
                "art-export"
            }));
            for (ext, label) in [
                ("pixelart", lang.t("art-sprite")),
                ("png", "PNG".into()),
                ("gif", "GIF".into()),
            ] {
                let button = ui.button(&label);
                let button = if ext == "gif" {
                    button.on_hover_text(lang.t("art-gif-hint"))
                } else {
                    button
                };
                if button.clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter(&label, &[ext])
                        .set_file_name(format!("Sprite.{ext}"))
                        .save_file()
                {
                    let d = &self.draft;
                    let cropped = d.selection.map(|area| d.crop(area));
                    let clip = cropped.as_ref().unwrap_or(&d.drawing);
                    match export(clip, d.frame, ext)
                        .and_then(|bytes| pixel_show::atomic_write(&path, &bytes))
                    {
                        Ok(()) => self.error.clear(),
                        Err(e) => self.error = e.to_string(),
                    }
                }
            }
        });
    }
}
