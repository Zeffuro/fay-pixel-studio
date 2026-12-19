use anyhow::{Context, Result, bail, ensure};
use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
use image::imageops::{self, FilterType};
use image::{
    AnimationDecoder, DynamicImage, Frame, Frames, ImageDecoder, ImageFormat, ImageReader, Limits,
    RgbaImage,
};
use pixel_core::Source;
use serde_json::Value;
use std::fs::File;
use std::io::{Cursor, Read};

const MAX_FILE: u64 = 64 * 1024 * 1024;
const MAX_PREPARED: usize = 64 * 1024 * 1024;
const MAX_FRAMES: usize = 1200;

mod intro;
mod placement;
pub use placement::{ImagePlacement, import_image};

struct PreparedFrame {
    end_ms: u64,
    rgba: Vec<u8>,
}

struct Media {
    frames: Vec<PreparedFrame>,
    repeat: bool,
    start_ms: u64,
}

impl Source for Media {
    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        let duration = self.frames.last().unwrap().end_ms;
        let time = if self.repeat {
            (ms % duration + self.start_ms) % duration
        } else {
            ms.saturating_add(self.start_ms).min(duration - 1)
        };
        let index = self.frames.partition_point(|frame| frame.end_ms <= time);
        let rgba = &self.frames[index].rgba;
        if pixels.len() == rgba.len() / 4 {
            pixels.as_flattened_mut().copy_from_slice(rgba);
        } else {
            pixels.fill([0; 4]);
        }
    }

    fn duration_ms(&self) -> Option<u64> {
        self.animated().then(|| {
            let duration = self.frames.last().unwrap().end_ms;
            if self.repeat {
                duration
            } else {
                duration - self.start_ms
            }
        })
    }

    fn animated(&self) -> bool {
        self.frames.len() > 1
    }

    fn loop_duration_ms(&self) -> Option<u64> {
        self.duration_ms().filter(|_| self.repeat)
    }

    fn holds_last_frame(&self) -> bool {
        self.animated() && !self.repeat
    }

    fn retained_bytes(&self) -> usize {
        self.frames.capacity() * size_of::<PreparedFrame>()
            + self
                .frames
                .iter()
                .map(|frame| frame.rgba.capacity())
                .sum::<usize>()
    }
}

pub fn prepare(config: &Value, size: (u32, u32)) -> Result<Box<dyn Source>> {
    let path = config["path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("Choose an image")?;
    let fit = fit_mode(config)?;
    let repeat = config["repeat"].as_bool().unwrap_or(false);
    let bytes = read_media(path)?;
    let trim = placement::trim(&bytes, config, size, || false)?;
    let mut media = prepare_cancellable(decode(&bytes)?, size, fit, repeat, trim, || false)?;
    if config["trim_intro"] == true && media.animated() {
        media.start_ms = media.intro_offset();
    }
    Ok(Box::new(media))
}

fn fit_mode(config: &Value) -> Result<Fit> {
    Ok(match config["fit"].as_str().unwrap_or("fit") {
        "fit" => Fit::Contain,
        "cover" => Fit::Cover,
        "stretch" => Fit::Stretch,
        _ => bail!("Unknown media scale mode"),
    })
}

fn read_media(path: &str) -> Result<Vec<u8>> {
    let metadata = std::fs::metadata(path).with_context(|| format!("Cannot open {path}"))?;
    ensure!(metadata.is_file(), "Expected a regular media file");
    ensure!(metadata.len() <= MAX_FILE, "Media file exceeds 64 MiB");
    let mut bytes = Vec::new();
    File::open(path)
        .with_context(|| format!("Cannot open {path}"))?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_FILE, "Media file exceeds 64 MiB");
    Ok(bytes)
}

pub fn validated_image(
    path: &str,
    size: (u32, u32),
    settings: &Value,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<u8>> {
    let bytes = read_media(path)?;
    let trim = placement::trim(&bytes, settings, size, &cancelled)?;
    prepare_cancellable(
        decode(&bytes)?,
        size,
        fit_mode(settings)?,
        false,
        trim,
        &cancelled,
    )?;
    ensure!(!cancelled(), "Import cancelled");
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Result<Frames<'_>> {
    let reader = Cursor::new(bytes);
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);

    let checked = |decoder: &dyn ImageDecoder| -> Result<()> {
        let (w, h) = decoder.dimensions();
        ensure!(
            (1..=16_777_216).contains(&(u64::from(w) * u64::from(h))),
            "Invalid media dimensions"
        );
        Ok(())
    };

    let image = match image::guess_format(bytes)? {
        ImageFormat::Gif => {
            let mut gif = GifDecoder::new(reader)?;
            gif.set_limits(limits)?;
            checked(&gif)?;
            return Ok(gif.into_frames());
        }
        ImageFormat::Png => {
            let png = PngDecoder::with_limits(reader, limits)?;
            checked(&png)?;
            if png.is_apng()? {
                return Ok(png.apng()?.into_frames());
            }
            DynamicImage::from_decoder(png)?
        }
        ImageFormat::WebP => {
            let mut webp = WebPDecoder::new(reader)?;
            webp.set_limits(limits)?;
            checked(&webp)?;
            if webp.has_animation() {
                return Ok(webp.into_frames());
            }
            DynamicImage::from_decoder(webp)?
        }
        format @ (ImageFormat::Bmp | ImageFormat::Jpeg) => {
            let mut reader = ImageReader::with_format(reader, format);
            reader.limits(limits);
            let decoder = reader.into_decoder()?;
            checked(&decoder)?;
            DynamicImage::from_decoder(decoder)?
        }
        _ => bail!("Unsupported image format"),
    };
    let frame = Frame::new(image.into_rgba8());
    Ok(Frames::new(Box::new(std::iter::once(Ok(frame)))))
}

#[cfg(test)]
fn prepare_frames(source: Frames<'_>, size: (u32, u32), fit: Fit, repeat: bool) -> Result<Media> {
    prepare_cancellable(source, size, fit, repeat, None, || false)
}

fn frame_limit((width, height): (u32, u32)) -> Result<usize> {
    ensure!(
        (1..=4096).contains(&width) && (1..=4096).contains(&height),
        "Invalid layer dimensions"
    );
    Ok(MAX_FRAMES.min(MAX_PREPARED / (width as usize * height as usize * 4)))
}

fn prepare_cancellable(
    source: Frames<'_>,
    size: (u32, u32),
    fit: Fit,
    repeat: bool,
    trim: Option<[u32; 4]>,
    cancelled: impl Fn() -> bool,
) -> Result<Media> {
    let max_frames = frame_limit(size)?;
    let mut frames = Vec::new();
    let mut elapsed = 0.0;
    for frame in source {
        ensure!(!cancelled(), "Import cancelled");
        ensure!(
            frames.len() < max_frames,
            "Animation exceeds 1200 frames or 64 MiB of prepared pixels"
        );
        let frame = frame?;
        let (num, den) = frame.delay().numer_denom_ms();
        let delay = if num == 0 {
            100.0
        } else {
            (num as f64 / den as f64).max(40.0)
        };
        elapsed += delay;
        let mut buffer = frame.into_buffer();
        if let Some([x, y, w, h]) = trim {
            buffer = imageops::crop_imm(&buffer, x, y, w, h).to_image();
        }
        frames.push(PreparedFrame {
            end_ms: elapsed.round() as u64,
            rgba: scale(buffer, size, fit)?.into_raw(),
        });
    }
    ensure!(!frames.is_empty(), "Media contains no frames");
    Ok(Media {
        frames,
        repeat,
        start_ms: 0,
    })
}

#[derive(Clone, Copy)]
enum Fit {
    Contain,
    Cover,
    Stretch,
}

fn contain((w, h): (u32, u32), (width, height): (u32, u32)) -> (u32, u32) {
    let ratio = (width as f64 / w as f64).min(height as f64 / h as f64);
    let scaled = |v: u32| ((v as f64 * ratio).round_ties_even() as u32).max(1);
    (scaled(w), scaled(h))
}

fn scale(mut image: RgbaImage, size: (u32, u32), fit: Fit) -> Result<RgbaImage> {
    let (w, h) = image.dimensions();
    let (width, height) = size;
    if size == (w, h) {
        return Ok(image);
    }
    let output = match fit {
        Fit::Contain => contain((w, h), size),
        Fit::Cover => {
            let (cw, ch) = contain(size, (w, h));
            if (cw, ch) != (w, h) {
                image = imageops::crop_imm(&image, (w - cw) / 2, (h - ch) / 2, cw, ch).to_image();
            }
            size
        }
        Fit::Stretch => size,
    };
    if output != image.dimensions() {
        ensure!(
            u64::from(image.width()) * u64::from(output.1) <= 8_388_608,
            "Resize buffer too large"
        );
        image = resize(image, output);
    }
    if output == size {
        return Ok(image);
    }
    let mut layer = RgbaImage::new(width, height);
    let left = i64::from((width - output.0) / 2);
    let top = i64::from((height - output.1) / 2);
    imageops::replace(&mut layer, &image, left, top);
    Ok(layer)
}

fn resize(mut image: RgbaImage, (width, height): (u32, u32)) -> RgbaImage {
    // Filter premultiplied channels so invisible RGB cannot tint translucent edges.
    for pixel in image.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    let mut resized = imageops::resize(&image, width, height, FilterType::Lanczos3);
    for pixel in resized.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = (u16::from(*channel) * 255 + alpha / 2)
                .checked_div(alpha)
                .unwrap_or(0)
                .min(255) as u8;
        }
    }
    resized
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Delay, Rgb, RgbImage, Rgba, codecs::gif::GifEncoder};
    use serde_json::json;

    fn sample(source: &dyn Source, time: u64) -> [u8; 4] {
        let mut pixels = [[0; 4]];
        source.paint(time, &mut pixels);
        pixels[0]
    }

    #[test]
    fn scaled_gif_loops_after_the_sum_of_unequal_delays() -> Result<()> {
        let mut bytes = Vec::new();
        let mut encoder = GifEncoder::new(&mut bytes);
        let red = [255, 0, 0, 255];
        let blue = [0, 0, 255, 255];
        for (color, delay) in [(red, 100), (blue, 200)] {
            let buffer = RgbaImage::from_pixel(16, 16, Rgba(color));
            encoder.encode_frame(Frame::from_parts(
                buffer,
                0,
                0,
                Delay::from_numer_denom_ms(delay, 1),
            ))?;
        }
        drop(encoder);
        let media = prepare_frames(decode(&bytes)?, (32, 32), Fit::Contain, true)?;
        let mut pixels = vec![[0; 4]; 1024];
        for (ms, color) in [(0, red), (99, red), (150, blue), (299, blue), (320, red)] {
            media.paint(ms, &mut pixels);
            assert!(pixels.iter().all(|p| *p == color), "{ms}");
        }
        Ok(())
    }

    #[test]
    fn tall_images_scale_to_square_and_wide_panels_in_every_mode() -> Result<()> {
        let image = RgbaImage::from_pixel(7, 80, Rgba([255; 4]));
        for (size, fitted_width) in [((32, 32), 3), ((64, 16), 1)] {
            for mode in ["fit", "cover", "stretch"] {
                let output = scale(image.clone(), size, fit_mode(&json!({"fit": mode}))?)?;
                assert_eq!(output.dimensions(), size);
                let width = if mode == "fit" { fitted_width } else { size.0 };
                let left = (size.0 - width) / 2;
                for (x, _, pixel) in output.enumerate_pixels() {
                    assert_eq!(
                        pixel[3] == 255,
                        (left..left + width).contains(&x),
                        "{mode} {size:?}"
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn gif_playback_survives_file_removal_and_honors_timing_and_repeat() -> Result<()> {
        let path = std::env::temp_dir().join(format!("pixel-source-{}.gif", std::process::id()));
        let mut encoder = GifEncoder::new(File::create_new(&path)?);
        let red = [255, 0, 0, 255];
        let green = [0, 255, 0, 255];
        for (color, delay) in [(red, 50), (green, 150)] {
            let buffer = RgbaImage::from_pixel(1, 1, Rgba(color));
            encoder.encode_frame(Frame::from_parts(
                buffer,
                0,
                0,
                Delay::from_numer_denom_ms(delay, 1),
            ))?;
        }
        drop(encoder);
        let once = prepare(&json!({"path": path}), (1, 1));
        let looping = prepare(&json!({"path": path, "repeat": true}), (1, 1));
        use pixel_core::{Canvas, Layer, Registry, Scene, SceneUpdate};
        let mut registry = Registry::default();
        crate::register(&mut registry)?;
        let layer = Layer::new("media", json!({"path": path, "repeat": true}));
        let mut scene = Scene {
            name: "Lights".into(),
            layers: vec![layer],
        };
        let prepared = scene.prepare(&registry, (1, 1));
        std::fs::remove_file(path)?;
        let once = once?;
        let looping = looping?;
        assert!(once.retained_bytes() >= 2 * (size_of::<PreparedFrame>() + 4));
        assert_eq!(once.duration_ms(), Some(200));
        assert_eq!(once.loop_duration_ms(), None);
        assert!(once.holds_last_frame());
        assert!(!looping.holds_last_frame());
        assert_eq!(looping.loop_duration_ms(), Some(200));
        assert!(once.animated());
        assert_eq!(sample(&*once, 49), red);
        assert_eq!(sample(&*once, 50), green);
        assert_eq!(sample(&*once, u64::MAX), green);
        assert_eq!(sample(&*looping, 199), green);
        assert_eq!(sample(&*looping, 200), red);
        let mut prepared = prepared?;
        let mut canvas = Canvas::default();
        let original = scene.clone();
        scene.layers[0].correction.saturation = 0;
        assert!(!original.same_content(&scene));
        assert_eq!(
            prepared.update_transforms(&scene)?,
            SceneUpdate::Transformed
        );
        assert_eq!(prepared.loop_duration_ms(), Some(200));
        prepared.render(49, &mut canvas);
        assert_eq!(canvas.rgb, [[54; 3]]);
        prepared.render(50, &mut canvas);
        assert_eq!(canvas.rgb, [[182; 3]]);
        assert_eq!(
            prepared.update_transforms(&original)?,
            SceneUpdate::Transformed
        );
        prepared.render(200, &mut canvas);
        assert_eq!(canvas.rgb, [[255, 0, 0]]);
        Ok(())
    }

    #[test]
    fn apng_preserves_alpha_and_frame_boundaries() -> Result<()> {
        let apng = [
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
            8, 6, 0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 8, 97, 99, 84, 76, 0, 0, 0, 2, 0, 0, 0, 0,
            243, 141, 147, 112, 0, 0, 0, 26, 102, 99, 84, 76, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 125, 3, 232, 0, 0, 222, 142, 150, 62, 0, 0, 0, 13, 73, 68,
            65, 84, 120, 156, 99, 144, 80, 214, 171, 7, 0, 1, 169, 0, 233, 158, 2, 132, 201, 0, 0,
            0, 26, 102, 99, 84, 76, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            175, 3, 232, 0, 0, 182, 200, 80, 211, 0, 0, 0, 17, 102, 100, 65, 84, 0, 0, 0, 2, 120,
            156, 99, 96, 248, 255, 255, 63, 0, 5, 255, 2, 254, 77, 2, 149, 212, 0, 0, 0, 0, 73, 69,
            78, 68, 174, 66, 96, 130,
        ];
        let media = prepare_frames(decode(&apng)?, (1, 1), Fit::Contain, false)?;
        assert_eq!(media.duration_ms(), Some(300));
        assert_eq!(sample(&media, 124), [24, 35, 46, 127]);
        assert_eq!(sample(&media, 125), [0, 255, 255, 255]);
        Ok(())
    }

    #[test]
    fn still_formats_have_no_intrinsic_timeline() -> Result<()> {
        let image = RgbImage::from_pixel(3, 2, Rgb([120, 120, 120]));
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Bmp,
            ImageFormat::WebP,
        ] {
            let mut cursor = Cursor::new(Vec::new());
            image.write_to(&mut cursor, format)?;
            let media = prepare_frames(decode(cursor.get_ref())?, (3, 2), Fit::Contain, true)?;
            assert!(!media.animated());
            assert_eq!(media.duration_ms(), None);
            let mut pixels = [[0; 4]; 6];
            media.paint(8_000, &mut pixels);
            for [r, g, b, a] in pixels {
                assert!(r.abs_diff(120) <= 1 && g.abs_diff(120) <= 1 && b.abs_diff(120) <= 1);
                assert_eq!(a, 255);
            }
        }
        Ok(())
    }

    #[test]
    fn scaling_centers_content_and_keeps_invisible_rgb_out_of_filtered_edges() -> Result<()> {
        let strip = RgbaImage::from_fn(4, 1, |x, _| Rgba([x as u8, 0, 0, 255]));
        let fit = scale(strip.clone(), (4, 3), Fit::Contain)?;
        assert_eq!(fit[(0, 0)].0, [0; 4]);
        assert_eq!(fit[(3, 1)], strip[(3, 0)]);
        assert_eq!(fit[(0, 2)].0, [0; 4]);
        let cover = scale(strip.clone(), (2, 1), Fit::Cover)?;
        assert_eq!(cover[(0, 0)], strip[(1, 0)]);
        assert_eq!(cover[(1, 0)], strip[(2, 0)]);
        let edge = RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 0]).unwrap();
        let stretched = scale(edge, (1, 2), Fit::Stretch)?;
        for pixel in stretched.pixels() {
            assert_eq!(&pixel.0[..3], &[255, 0, 0]);
            assert!(pixel[3].abs_diff(128) <= 1);
        }
        Ok(())
    }

    #[test]
    fn short_and_missing_delays_have_stable_playback_boundaries() -> Result<()> {
        let frames = [0, 10, 70].into_iter().enumerate().map(|(index, delay)| {
            let buffer = RgbaImage::from_pixel(1, 1, Rgba([index as u8, 0, 0, 255]));
            Ok(Frame::from_parts(
                buffer,
                0,
                0,
                Delay::from_numer_denom_ms(delay, 1),
            ))
        });
        let media = prepare_frames(Frames::new(Box::new(frames)), (1, 1), Fit::Contain, false)?;
        assert_eq!(media.duration_ms(), Some(210));
        assert_eq!(sample(&media, 99)[0], 0);
        assert_eq!(sample(&media, 100)[0], 1);
        assert_eq!(sample(&media, 139)[0], 1);
        assert_eq!(sample(&media, 140)[0], 2);
        Ok(())
    }

    #[test]
    fn oversized_canvas_fails_before_decompressing_frames() -> Result<()> {
        let mut gif = Vec::new();
        GifEncoder::new(&mut gif).encode_frame(Frame::new(RgbaImage::new(1, 1)))?;
        for (width, height) in [(8193u16, 1u16), (8192, 8192)] {
            gif[6..8].copy_from_slice(&width.to_le_bytes());
            gif[8..10].copy_from_slice(&height.to_le_bytes());
            assert!(decode(&gif).is_err());
        }
        Ok(())
    }
    #[test]
    fn non_file_media_is_rejected_before_opening() {
        let config = json!({"path": std::env::temp_dir()});
        let error = prepare(&config, (1, 1)).err().unwrap();
        assert_eq!(error.to_string(), "Expected a regular media file");
    }

    #[test]
    fn invalid_inputs_and_excess_frames_fail_without_partial_playback() {
        assert!(decode(b"GIF89a").is_err());
        assert!(prepare(&json!({}), (1, 1)).is_err());
        let frames = |count| {
            Frames::new(Box::new(
                (0..count).map(|_| Ok(Frame::new(RgbaImage::new(1, 1)))),
            ))
        };
        for (count, size) in [
            (0, (1, 1)),
            (1, (0, 2)),
            (1, (u32::MAX, 1)),
            (MAX_FRAMES + 1, (1, 1)),
        ] {
            assert!(prepare_frames(frames(count), size, Fit::Contain, false).is_err());
        }
    }
}
