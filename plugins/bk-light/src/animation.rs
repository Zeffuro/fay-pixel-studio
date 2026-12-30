use crate::act1025::{FILE_LIMIT, Kind, png_payload};
use anyhow::{Result, ensure};
use gif::{DisposalMethod, Encoder, Frame, Repeat};
use pixel_outputs::WireFrame;
use std::collections::BTreeMap;

pub struct Upload {
    pub kind: Kind,
    pub data: Vec<u8>,
}

pub(crate) fn encode_saved(
    frames: &[(WireFrame, u16)],
    stamp: Option<u32>,
) -> Result<(Upload, Option<Vec<u8>>)> {
    let Some(stamp) = stamp else {
        return Ok((encode(frames)?, None));
    };
    let mut controls = Vec::new();
    let clip = encode_clip(frames, false, |offset| controls.push(offset))?;
    if clip.kind != Kind::Gif || clip.data.len() <= crate::act1025::WINDOW {
        return Ok((clip, None));
    }

    // Firmware 14.02 may report completion after block one for a repeated file.
    // Vary only the unused transparent index of opaque frames, keeping the cache key stable.
    let mut wire = clip.data.clone();
    let bits = (wire[10] & 7) + 1;
    let mask = 255 >> (8 - bits);
    let mut tag = stamp.max(1);
    for start in controls {
        let [0x21, 0xf9, 4, flags, _, _, index, 0] = &mut wire[start..start + 8] else {
            anyhow::bail!("Unexpected GIF control block")
        };
        ensure!(*flags & 1 == 0, "Expected opaque GIF frames");
        *index = tag as u8 & mask;
        tag >>= bits;
        if tag == 0 {
            break;
        }
    }
    Ok((clip, Some(wire)))
}

// A PNG carries no hold time. Two equal GIF frames keep the requested delay.
pub fn timed_still(frame: &WireFrame, ticks: u16) -> Option<[(WireFrame, u16); 2]> {
    (ticks >= 2).then(|| {
        [
            (frame.clone(), ticks - ticks / 2),
            (frame.clone(), ticks / 2),
        ]
    })
}

pub fn encode(frames: &[(WireFrame, u16)]) -> Result<Upload> {
    encode_clip(frames, false, |_| {})
}

pub fn encode_once(frames: &[(WireFrame, u16)]) -> Result<Upload> {
    ensure!(
        frames.len() >= 2,
        "A one-shot sequence requires multiple frames"
    );
    encode_clip(frames, true, |_| {})
}

fn encode_clip(
    frames: &[(WireFrame, u16)],
    once: bool,
    mut frame_start: impl FnMut(usize),
) -> Result<Upload> {
    let Some((first, _)) = frames.first() else {
        anyhow::bail!("Empty animation")
    };
    ensure!(
        matches!((first.width, first.height), (64, 16) | (32, 32)),
        "Unsupported BK-Light size"
    );
    ensure!(frames.len() <= 300, "Clip too long");
    if frames.len() == 1 {
        ensure!(frames[0].1 > 0, "Invalid clip");
        return Ok(Upload {
            kind: Kind::Png,
            data: png_payload(first)?,
        });
    }
    for (frame, delay) in frames {
        frame.validate().map_err(anyhow::Error::msg)?;
        ensure!(
            *delay > 0
                && frame.width == first.width
                && frame.height == first.height
                && frame.panel_id == first.panel_id,
            "Invalid clip"
        );
    }
    let mut ids = BTreeMap::new();
    let mut palette = vec![];
    for rgb in frames.iter().flat_map(|(f, _)| &f.pixels) {
        let count = ids.len();
        ids.entry(*rgb).or_insert_with(|| {
            palette.push(*rgb);
            count as u8
        });
        ensure!(
            once || ids.len() <= 256,
            "Use live output for true-color animations"
        );
    }
    if ids.len() > 256 {
        let stride = palette.len().div_ceil(8192);
        let mut sample: Vec<_> = palette.iter().step_by(stride).copied().collect();
        sample.push([0; 3]);
        palette = crate::palette::palette(&sample, 32);
        for (color, index) in &mut ids {
            *index = crate::palette::nearest(color, &palette);
        }
    }
    let (width, height) = (first.width as u16, first.height as u16);
    let mut encoder = Encoder::new(Vec::new(), width, height, palette.as_flattened())?;
    if !once {
        encoder.set_repeat(Repeat::Infinite)?;
    }
    for (i, (frame, delay)) in frames.iter().enumerate() {
        // Keep the last card visible during the next transfer without extending the Studio cue.
        let guard = if once && i + 1 == frames.len() {
            150
        } else {
            0
        };
        // The panel expects opaque full frames sharing the global palette.
        let indices: Vec<_> = frame.pixels.iter().map(|p| ids[p]).collect();
        frame_start(encoder.get_ref().len());
        encoder.write_frame(&Frame {
            width,
            height,
            delay: delay
                .checked_add(guard)
                .ok_or_else(|| anyhow::anyhow!("Clip delay overflow"))?,
            dispose: DisposalMethod::Keep,
            buffer: indices.into(),
            ..Default::default()
        })?;
    }
    let data = encoder.into_inner()?;
    ensure!(data.len() <= FILE_LIMIT, "Animation exceeds 48 KiB");
    Ok(Upload {
        kind: Kind::Gif,
        data,
    })
}
