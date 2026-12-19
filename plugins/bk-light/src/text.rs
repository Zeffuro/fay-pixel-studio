use crate::act1025::{Ack, LIVE_SLOT, ProtocolError};
use anyhow::{Context, Result, bail, ensure};
use image::{ExtendedColorType, codecs::jpeg::JpegEncoder};
use pixel_outputs::{NativeText, TextEffect, TextTile};

fn strip_jfif(jpeg: &mut Vec<u8>) -> Result<()> {
    let [
        0xff,
        0xd8,
        0xff,
        0xe0,
        hi,
        lo,
        b'J',
        b'F',
        b'I',
        b'F',
        0,
        ..,
    ] = jpeg.as_slice()
    else {
        bail!("Missing JPEG metadata header");
    };
    // The encoder writes the frame header before its quantization tables.
    let end = 4 + usize::from(u16::from_be_bytes([*hi, *lo]));
    ensure!(
        end >= 20 && jpeg.get(end) == Some(&0xff),
        "Invalid JPEG metadata length"
    );
    jpeg.drain(2..end);
    Ok(())
}

fn append_image(packet: &mut Vec<u8>, pixels: &[[u8; 3]; 256]) -> Result<()> {
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 95).encode(
        pixels.as_flattened(),
        16,
        16,
        ExtendedColorType::Rgb8,
    )?;
    strip_jfif(&mut jpeg)?;
    packet.push(8);
    packet.extend_from_slice(&u16::try_from(jpeg.len())?.to_le_bytes());
    packet.push(0);
    packet.extend_from_slice(&jpeg);
    Ok(())
}

pub fn text_packet(text: &NativeText) -> Result<Vec<u8>> {
    let count = text.tiles.len();
    ensure!(
        (1..=255).contains(&count),
        "Native text requires 1–255 tiles"
    );
    let images = text
        .tiles
        .iter()
        .filter(|t| matches!(t, TextTile::Image(_)))
        .count();
    ensure!(
        (count + images) * 8 <= 2040,
        "Native text exceeds 2040 pixels"
    );
    ensure!((1..=100).contains(&text.speed), "Invalid native text speed");
    let effect = match text.effect {
        TextEffect::Fixed => 0,
        TextEffect::Left => 1,
        TextEffect::Right => 2,
        TextEffect::Blink => 5,
        TextEffect::Breathe => 6,
        TextEffect::Snow => 7,
        TextEffect::Laser => 8,
    };

    let mut packet = Vec::with_capacity(29 + 20 * count);
    packet.resize(15, 0);
    packet[3] = 1;
    packet[14] = LIVE_SLOT;
    packet.extend_from_slice(&[count as u8, 0, 1, 1, effect, text.speed, 0]);
    packet.extend_from_slice(&text.foreground);
    packet.extend_from_slice(&[0; 4]);
    // Stock right-scroll inserts each new cell at the left edge.
    for i in 0..count {
        let index = if text.effect == TextEffect::Right {
            count - 1 - i
        } else {
            i
        };
        match &text.tiles[index] {
            TextTile::Glyph(rows) => {
                packet.push(0);
                packet.extend_from_slice(&text.foreground);
                packet.extend_from_slice(rows);
            }
            TextTile::Image(pixels) => append_image(&mut packet, pixels)?,
        }
    }
    let length = u16::try_from(packet.len()).context("Native text exceeds 65535 bytes")?;
    packet[..2].copy_from_slice(&length.to_le_bytes());
    packet[5..9].copy_from_slice(&u32::from(length - 15).to_le_bytes());
    let crc = crc32fast::hash(&packet[15..]);
    packet[9..13].copy_from_slice(&crc.to_le_bytes());
    Ok(packet)
}

pub(crate) fn text_ack(note: &[u8]) -> Result<Ack, ProtocolError> {
    match note {
        [5, 0, 0, 1, 3] => Ok(Ack::Accepted),
        [5, 0, 0, 1, 0 | 1] => Ok(Ack::Pending),
        [5, 0, 0, 1, status] => Err(ProtocolError::Rejected(*status)),
        _ => Ok(Ack::Ignore),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_scroll_reverses_cell_order_without_mirroring_the_bitmap() {
        let text = NativeText {
            tiles: [1, 2, 4].map(|row| TextTile::Glyph([row; 16])).into(),
            foreground: [255; 3],
            effect: TextEffect::Right,
            speed: 80,
        };
        let packet = text_packet(&text).unwrap();
        assert_eq!([packet[33], packet[53], packet[73]], [4, 2, 1]);
        assert_eq!(packet[9..13], crc32fast::hash(&packet[15..]).to_le_bytes());
    }

    #[test]
    fn image_block_preserves_rgb_orientation_and_moves_as_one_cell_with_the_gap() {
        let colors = [[91, 4, 6], [7, 103, 2], [4, 3, 119], [82, 62, 7]];
        let pixels = std::array::from_fn(|i| colors[2 * (i / 128) + (i % 16) / 8]);
        let mut text = NativeText {
            tiles: vec![
                TextTile::Glyph([1; 16]),
                TextTile::Image(Box::new(pixels)),
                TextTile::Glyph([4; 16]),
                TextTile::Glyph([0; 16]),
            ],
            foreground: [19, 38, 57],
            effect: TextEffect::Left,
            speed: 46,
        };
        let left = text_packet(&text).unwrap();
        text.effect = TextEffect::Right;
        let right = text_packet(&text).unwrap();
        for (packet, direction) in [(&left, 1), (&right, 2)] {
            assert_eq!(packet[..2], (packet.len() as u16).to_le_bytes());
            assert_eq!(packet[2..5], [0, 1, 0]);
            assert_eq!(packet[5..9], ((packet.len() - 15) as u32).to_le_bytes());
            assert_eq!(packet[9..13], crc32fast::hash(&packet[15..]).to_le_bytes());
            assert_eq!(packet[13..22], [0, 101, 4, 0, 1, 1, direction, 46, 0]);
        }
        assert_eq!(left[29..33], [0, 19, 38, 57]);
        assert_eq!(left[33..49], [1; 16]);
        assert_eq!((left[49], left[52]), (8, 0));
        let end = 53 + usize::from(u16::from_le_bytes([left[50], left[51]]));
        assert_eq!(left.len(), end + 40);
        let jpeg = &left[53..end];
        assert_eq!(jpeg[..2], [0xff, 0xd8]);
        assert_eq!(jpeg[jpeg.len() - 2..], [0xff, 0xd9]);
        assert!(!jpeg.windows(5).any(|s| s == b"JFIF\0"));
        let decoded = image::load_from_memory(jpeg).unwrap().to_rgb8();
        assert_eq!(decoded.dimensions(), (16, 16));
        for (actual, expected) in decoded.as_raw().iter().zip(pixels.as_flattened()) {
            assert!(actual.abs_diff(*expected) <= 4);
        }
        assert_eq!(left[end + 4..end + 20], [4; 16]);
        assert_eq!(left[end + 24..], [0; 16]);
        assert_eq!(right[29..49], left[end + 20..]);
        assert_eq!(right[49..69], left[end..end + 20]);
        assert_eq!(right[69..end + 20], left[49..end]);
        assert_eq!(right[end + 20..], left[29..49]);
    }

    #[test]
    fn malformed_jfif_lengths_cannot_truncate_the_encoded_image() {
        for size in [0, 1, 15, 17, u16::MAX] {
            let mut jpeg = b"\xff\xd8\xff\xe0\0\0JFIF\0\x01\x02\0\0\x01\0\x01\0\0\xff\xc0".to_vec();
            jpeg[4..6].copy_from_slice(&size.to_be_bytes());
            assert!(strip_jfif(&mut jpeg).is_err());
        }
        assert!(strip_jfif(&mut vec![0xff, 0xd8, 0xff, 0xe0]).is_err());
    }

    #[test]
    fn mixed_text_checks_pixel_width_and_packet_length_independently() {
        let image = TextTile::Image(Box::new([[27, 38, 93]; 256]));
        let mut text = NativeText {
            tiles: vec![TextTile::Glyph([1; 16]); 253],
            foreground: [12; 3],
            effect: TextEffect::Left,
            speed: 46,
        };
        text.tiles.push(image.clone());
        assert_eq!(text_packet(&text).unwrap()[15], 254);
        text.tiles.push(TextTile::Glyph([0; 16]));
        assert!(
            text_packet(&text)
                .unwrap_err()
                .to_string()
                .contains("2040 pixels")
        );
        text.tiles = vec![image; 127];
        assert!(
            text_packet(&text)
                .unwrap_err()
                .to_string()
                .contains("65535 bytes")
        );
    }

    #[test]
    fn black_background_matches_padded_ten_row_records_and_body_crc() {
        let text = NativeText {
            tiles: vec![
                TextTile::Glyph([0, 0, 0, 1, 2, 4, 8, 16, 32, 64, 128, 255, 1, 0, 0, 0]),
                TextTile::Glyph([0, 0, 0, 128, 64, 32, 16, 8, 4, 2, 1, 255, 128, 0, 0, 0]),
            ],
            foreground: [0x12, 0xab, 0xef],
            effect: TextEffect::Left,
            speed: 0x50,
        };
        let packet = text_packet(&text).unwrap();
        assert_eq!(
            &packet[..15],
            &[69, 0, 0, 1, 0, 54, 0, 0, 0, 0xd8, 0x1f, 0x29, 0x06, 0, 101]
        );
        assert_eq!(
            &packet[15..30],
            &[2, 0, 1, 1, 1, 0x50, 0, 0x12, 0xab, 0xef, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            &packet[30..50],
            &[
                0x12, 0xab, 0xef, 0, 0, 0, 1, 2, 4, 8, 16, 32, 64, 128, 255, 1, 0, 0, 0, 0
            ]
        );
        assert_eq!(
            &packet[50..],
            &[
                0x12, 0xab, 0xef, 0, 0, 0, 128, 64, 32, 16, 8, 4, 2, 1, 255, 128, 0, 0, 0
            ]
        );
    }

    #[test]
    fn bounds_and_effects_are_checked_before_encoding() {
        let mut text = NativeText {
            tiles: vec![],
            foreground: [255; 3],
            effect: TextEffect::Left,
            speed: 0x50,
        };
        assert!(text_packet(&text).is_err());
        text.tiles = vec![TextTile::Glyph([1; 16]); 256];
        assert!(text_packet(&text).is_err());
        text.tiles.pop();
        let packet = text_packet(&text).unwrap();
        assert_eq!(packet.len(), 5129);
        assert_eq!(&packet[..9], &[9, 20, 0, 1, 0, 250, 19, 0, 0]);
        assert_eq!(packet[15], 255);
        assert_eq!(&packet[packet.len() - 16..], &[1; 16]);
        text.tiles.truncate(1);
        for (effect, code) in [
            (TextEffect::Fixed, 0),
            (TextEffect::Left, 1),
            (TextEffect::Right, 2),
            (TextEffect::Blink, 5),
            (TextEffect::Breathe, 6),
            (TextEffect::Snow, 7),
            (TextEffect::Laser, 8),
        ] {
            text.effect = effect;
            let packet = text_packet(&text).unwrap();
            assert_eq!(packet.len(), 49);
            assert_eq!(packet[19], code);
        }
        for speed in [0, 1, 100, 101, 255] {
            text.speed = speed;
            assert_eq!(text_packet(&text).is_ok(), matches!(speed, 1 | 100));
        }
    }

    #[test]
    fn only_a_complete_matching_text_ack_finishes_the_transfer() {
        for note in [
            &[][..],
            &[5, 0, 0, 1],
            &[6, 0, 0, 1, 3],
            &[5, 0, 0, 1, 3, 0],
            &[5, 0, 1, 0, 3],
        ] {
            assert_eq!(text_ack(note), Ok(Ack::Ignore));
        }
        for status in [0, 1] {
            assert_eq!(text_ack(&[5, 0, 0, 1, status]), Ok(Ack::Pending));
        }
        assert_eq!(text_ack(&[5, 0, 0, 1, 2]), Err(ProtocolError::Rejected(2)));
        assert_eq!(text_ack(&[5, 0, 0, 1, 3]), Ok(Ack::Accepted));
    }
}
