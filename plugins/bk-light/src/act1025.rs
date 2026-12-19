use pixel_outputs::WireFrame;
use std::fmt;

pub const LIVE_SLOT: u8 = 101;
pub const WINDOW: usize = 12 * 1024;
pub const FILE_LIMIT: usize = 48 * 1024;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Png = 2,
    Gif = 3,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Ack {
    Ignore,
    Pending,
    Accepted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    FileSize,
    InvalidSlot,
    InvalidFrame,
    Encoding(String),
    Rejected(u8),
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FileSize => f.write_str("Panel file must be between 1 byte and 48 KiB"),
            Self::InvalidSlot => f.write_str("Invalid panel slot"),
            Self::InvalidFrame => f.write_str("Invalid RGB frame"),
            Self::Encoding(message) => write!(f, "PNG encoding failed: {message}"),
            Self::Rejected(code) => write!(f, "Panel rejected command with status {code}"),
        }
    }
}

impl std::error::Error for ProtocolError {}

pub fn file_windows(kind: Kind, data: &[u8], slot: u8) -> Result<Vec<Vec<u8>>, ProtocolError> {
    if !(1..=FILE_LIMIT).contains(&data.len()) {
        return Err(ProtocolError::FileSize);
    }
    if !matches!(slot, 1..=10 | LIVE_SLOT) {
        return Err(ProtocolError::InvalidSlot);
    }
    let crc = crc32fast::hash(data);
    let mut windows = Vec::new();
    for (index, chunk) in data.chunks(WINDOW).enumerate() {
        let length = chunk.len() + 15;
        let mut bytes = Vec::with_capacity(length);
        bytes.extend_from_slice(&(length as u16).to_le_bytes());
        bytes.extend_from_slice(&[kind as u8, 0, if index == 0 { 0 } else { 2 }]);
        bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&crc.to_le_bytes());
        bytes.extend_from_slice(&[if kind == Kind::Gif { 2 } else { 0 }, slot]);
        bytes.extend_from_slice(chunk);
        windows.push(bytes);
    }
    Ok(windows)
}

pub fn file_ack(kind: Kind, final_window: bool, note: &[u8]) -> Result<Ack, ProtocolError> {
    match note {
        [5, 0, opcode, 0, status] if *opcode == kind as u8 => match *status {
            0 | 1 if final_window => Ok(Ack::Pending),
            0 | 1 => Ok(Ack::Accepted),
            3 if final_window => Ok(Ack::Accepted),
            3 => Ok(Ack::Ignore),
            code => Err(ProtocolError::Rejected(code)),
        },
        _ => Ok(Ack::Ignore),
    }
}

pub fn show_slots(slots: &[u8]) -> Result<Vec<u8>, ProtocolError> {
    if !(1..=10).contains(&slots.len()) || slots.iter().any(|slot| !(1..=10).contains(slot)) {
        return Err(ProtocolError::InvalidSlot);
    }
    let count = slots.len() as u8;
    let mut bytes = vec![6 + count, 0, 8, 0x80, count, 0];
    bytes.extend_from_slice(slots);
    Ok(bytes)
}

pub fn show_ack(note: &[u8]) -> Result<Ack, ProtocolError> {
    match note {
        [_, _, 8, 0x80, 0 | 1 | 3, ..] => Ok(Ack::Accepted),
        [_, _, 8, 0x80, code, ..] => Err(ProtocolError::Rejected(*code)),
        _ => Ok(Ack::Ignore),
    }
}

impl From<png::EncodingError> for ProtocolError {
    fn from(error: png::EncodingError) -> Self {
        Self::Encoding(error.to_string())
    }
}

pub fn png_payload(frame: &WireFrame) -> Result<Vec<u8>, ProtocolError> {
    encode_png(frame, true)
}

pub(crate) fn encode_png(frame: &WireFrame, allow_palette: bool) -> Result<Vec<u8>, ProtocolError> {
    frame.validate().map_err(|_| ProtocolError::InvalidFrame)?;
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, frame.width, frame.height);
    encoder.set_deflate_compression(png::DeflateCompression::Level(3));
    let indexed;
    let pixels = if allow_palette && let Some((palette, packed)) = indexed_pixels(frame) {
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Four);
        encoder.set_palette(palette);
        indexed = packed;
        &indexed[..]
    } else {
        encoder.set_color(png::ColorType::Rgb);
        frame.pixels.as_flattened()
    };
    let mut writer = encoder.write_header()?;
    writer.write_image_data(pixels)?;
    writer.finish()?;
    if bytes.len() > FILE_LIMIT {
        return Err(ProtocolError::FileSize);
    }
    Ok(bytes)
}

fn indexed_pixels(frame: &WireFrame) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut palette = Vec::new();
    let mut packed = Vec::new();
    for row in frame.pixels.chunks_exact(frame.width as usize) {
        for (x, pixel) in row.iter().enumerate() {
            let index = match palette.iter().position(|color| color == pixel) {
                Some(index) => index as u8,
                None if palette.len() == 16 => return None,
                None => {
                    palette.push(*pixel);
                    palette.len() as u8 - 1
                }
            };
            if x % 2 == 0 {
                packed.push(index << 4);
            } else {
                *packed.last_mut().unwrap() |= index;
            }
        }
    }
    (palette.len() >= 3).then(|| (palette.into_flattened(), packed))
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn png_packets_use_volatile_and_stored_headers() {
        let live = file_windows(Kind::Png, b"tiny", LIVE_SLOT).unwrap();
        assert_eq!(
            live,
            [b"\x13\0\x02\0\0\x04\0\0\0\xc9\x97\xb8\x50\0\x65tiny".to_vec()]
        );
        let saved = file_windows(Kind::Png, b"still", 10).unwrap();
        assert_eq!(
            saved,
            [b"\x14\0\x02\0\0\x05\0\0\0\xbe\xa3\x47\x56\0\x0astill".to_vec()]
        );
    }

    #[test]
    fn gif_windows_match_reference_packets_up_to_limit() {
        let pattern: Vec<_> = (0..=255).collect();
        for (copies, slot, checksums) in [
            (55, LIVE_SLOT, vec![0x83b819bb, 0xa04bec2b]),
            (192, 1, vec![0xa95760a8, 0x4ce372e4, 0x4ce372e4, 0x4ce372e4]),
        ] {
            let data = pattern.repeat(copies);
            let windows = file_windows(Kind::Gif, &data, slot).unwrap();
            assert_eq!(windows.len(), checksums.len());
            for ((window, chunk), expected) in
                windows.iter().zip(data.chunks(WINDOW)).zip(checksums)
            {
                assert_eq!(&window[15..], chunk);
                assert_eq!(crc32fast::hash(window), expected);
            }
        }
        let exact = file_windows(Kind::Png, &vec![1; WINDOW], LIVE_SLOT).unwrap();
        assert_eq!(exact.len(), 1);
    }

    #[test]
    fn invalid_files_and_storage_slots_are_rejected() {
        for data in [vec![], vec![0; FILE_LIMIT + 1]] {
            assert_eq!(
                file_windows(Kind::Gif, &data, LIVE_SLOT),
                Err(ProtocolError::FileSize)
            );
        }
        for slot in [0, 11, 100, 102, 255] {
            assert_eq!(
                file_windows(Kind::Png, b"x", slot),
                Err(ProtocolError::InvalidSlot)
            );
        }
        for slots in [&[][..], &[1, 0], &[11], &[LIVE_SLOT], &[2; 11]] {
            assert_eq!(show_slots(slots), Err(ProtocolError::InvalidSlot));
        }
        assert_eq!(show_slots(&[6]).unwrap(), [7, 0, 8, 128, 1, 0, 6]);
        assert_eq!(
            show_slots(&[10, 1, 10]).unwrap(),
            [9, 0, 8, 128, 3, 0, 10, 1, 10]
        );
        assert_eq!(show_ack(&[5, 0, 8, 128, 3]), Ok(Ack::Accepted));
        assert_eq!(
            show_ack(&[5, 0, 8, 128, 2]),
            Err(ProtocolError::Rejected(2))
        );
        assert_eq!(show_ack(&[5, 0, 8, 0, 3]), Ok(Ack::Ignore));
    }

    #[test]
    fn progress_and_unrelated_packets_cannot_confirm_final_window() {
        for note in [
            &[][..],
            &[5, 0, 2, 0],
            &[5, 0, 4, 128, 1],
            &[5, 0, 3, 0, 3],
            &[5, 0, 2, 0, 3, 0],
        ] {
            assert_eq!(file_ack(Kind::Png, true, note), Ok(Ack::Ignore));
        }
        for status in [0, 1] {
            let progress = [5, 0, 3, 0, status];
            assert_eq!(file_ack(Kind::Gif, true, &progress), Ok(Ack::Pending));
            assert_eq!(file_ack(Kind::Gif, false, &progress), Ok(Ack::Accepted));
        }
        for last in [true, false] {
            assert_eq!(
                file_ack(Kind::Png, last, &[5, 0, 2, 0, 2]),
                Err(ProtocolError::Rejected(2))
            );
        }
        let done = [5, 0, 2, 0, 3];
        assert_eq!(file_ack(Kind::Png, false, &done), Ok(Ack::Ignore));
        assert_eq!(file_ack(Kind::Png, true, &done), Ok(Ack::Accepted));
    }

    #[test]
    fn rgb_and_indexed_png_round_trip_odd_widths_without_alpha() {
        for count in [1, 2, 3, 16, 17] {
            let frame = WireFrame {
                panel_id: "A".into(),
                width: 9,
                height: 2,
                pixels: (0..18).map(|i| [i % count, 0, 0]).collect(),
            };
            let mut decoder = png::Decoder::new(Cursor::new(png_payload(&frame).unwrap()));
            decoder.set_transformations(png::Transformations::EXPAND);
            let mut reader = decoder.read_info().unwrap();
            let info = reader.info();
            assert!(info.trns.is_none());
            let expected = if (3..=16).contains(&count) {
                (png::ColorType::Indexed, png::BitDepth::Four)
            } else {
                (png::ColorType::Rgb, png::BitDepth::Eight)
            };
            assert_eq!((info.color_type, info.bit_depth), expected);
            let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
            let image = reader.next_frame(&mut pixels).unwrap();
            assert_eq!((image.width, image.height), (9, 2));
            assert_eq!(image.color_type, png::ColorType::Rgb);
            assert_eq!(pixels, frame.pixels.as_flattened());
        }
    }

    #[test]
    fn png_rejects_bad_dimensions_and_pixel_counts() {
        let mut frame = WireFrame {
            panel_id: "A".into(),
            width: 0,
            height: 1,
            pixels: vec![],
        };
        assert_eq!(png_payload(&frame), Err(ProtocolError::InvalidFrame));
        frame.width = 1;
        assert_eq!(png_payload(&frame), Err(ProtocolError::InvalidFrame));
    }
}
