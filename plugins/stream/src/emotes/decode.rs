use super::Icon;
use image::{
    AnimationDecoder, DynamicImage, Frames, ImageDecoder, ImageFormat, Limits, RgbaImage,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
    imageops::{FilterType, replace},
};
use std::io::Cursor;

pub(super) const MAX_BYTES: u64 = 1024 * 1024;
const MAX_FRAMES: usize = 120;

pub(super) fn icon(bytes: &[u8]) -> Option<Icon> {
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(256);
    limits.max_image_height = Some(256);
    limits.max_alloc = Some(4 * 1024 * 1024);
    let data = Cursor::new(bytes);
    let still = match image::guess_format(bytes).ok()? {
        ImageFormat::Gif => {
            let mut gif = GifDecoder::new(data).ok()?;
            gif.set_limits(limits).ok()?;
            return animation(gif.into_frames());
        }
        ImageFormat::WebP => {
            let mut webp = WebPDecoder::new(data).ok()?;
            webp.set_limits(limits).ok()?;
            if webp.has_animation() {
                return animation(webp.into_frames());
            }
            DynamicImage::from_decoder(webp).ok()?
        }
        ImageFormat::Png => {
            let png = PngDecoder::with_limits(data, limits).ok()?;
            if png.is_apng().ok()? {
                return animation(png.apng().ok()?.into_frames());
            }
            DynamicImage::from_decoder(png).ok()?
        }
        _ => return None,
    };
    Some(Icon {
        frames: vec![(100, fit(still.into_rgba8())?)],
    })
}

fn animation(input: Frames<'_>) -> Option<Icon> {
    let mut frames = Vec::new();
    for frame in input.take(MAX_FRAMES) {
        let frame = frame.ok()?;
        let (num, den) = frame.delay().numer_denom_ms();
        let ms = (num / den).clamp(10, 10_000);
        frames.push((ms, fit(frame.into_buffer())?));
    }
    (!frames.is_empty()).then_some(Icon { frames })
}

fn fit(mut rgba: RgbaImage) -> Option<Vec<u8>> {
    if rgba.is_empty() {
        return None;
    }
    // Interpolate premultiplied colors so transparent borders don't darken the artwork.
    for pixel in rgba.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for c in &mut pixel.0[..3] {
            *c = ((u16::from(*c) * alpha + 127) / 255) as u8;
        }
    }
    let mut small = DynamicImage::ImageRgba8(rgba)
        .resize(16, 16, FilterType::Triangle)
        .into_rgba8();
    for pixel in small.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for c in &mut pixel.0[..3] {
            *c = (u16::from(*c) * 255 + alpha / 2)
                .checked_div(alpha)
                .unwrap_or(0)
                .min(255) as u8;
        }
    }
    let mut output = RgbaImage::new(16, 16);
    replace(
        &mut output,
        &small,
        (16 - i64::from(small.width())) / 2,
        (16 - i64::from(small.height())) / 2,
    );
    Some(output.into_raw())
}
