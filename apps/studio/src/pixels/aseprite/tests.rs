use super::*;
use flate2::{Compression, write::ZlibEncoder};
use pixel_sources::art::Drawing;
use std::io::Write;

fn block(kind: u16, bytes: &[u8]) -> Vec<u8> {
    let mut result = ((bytes.len() + 6) as u32).to_le_bytes().to_vec();
    result.extend(kind.to_le_bytes());
    result.extend(bytes);
    result
}

fn file(depth: u16, frames: Vec<Vec<Vec<u8>>>) -> Vec<u8> {
    let mut output = vec![0; 128];
    output[4..6].copy_from_slice(&0xa5e0u16.to_le_bytes());
    output[6..8].copy_from_slice(&(frames.len() as u16).to_le_bytes());
    output[8..12].copy_from_slice(&[2, 0, 1, 0]);
    output[12..14].copy_from_slice(&depth.to_le_bytes());
    output[14] = 1;
    output[18] = 150;
    for (index, chunks) in frames.into_iter().enumerate() {
        let mut frame = vec![0; 10];
        frame[0..2].copy_from_slice(&(chunks.len() as u16).to_le_bytes());
        if index != 0 {
            frame[2] = 240;
            frame[0..2].fill(255);
            frame[6..10].copy_from_slice(&(chunks.len() as u32).to_le_bytes());
        }
        frame.extend(chunks.concat());
        output.extend(block(0xf1fa, &frame));
    }
    let len = output.len() as u32;
    output[..4].copy_from_slice(&len.to_le_bytes());
    output
}

fn layer(flags: u8, name: &str) -> Vec<u8> {
    let mut bytes = vec![0; 16];
    bytes[0] = flags;
    bytes[12] = 100;
    bytes.extend((name.len() as u16).to_le_bytes());
    bytes.extend(name.as_bytes());
    block(0x2004, &bytes)
}

fn cel(layer: u8, x: i16, alpha: u8, kind: u8, bytes: &[u8]) -> Vec<u8> {
    let mut raw = vec![0; 16];
    raw[0] = layer;
    raw[2..4].copy_from_slice(&x.to_le_bytes());
    raw[6] = alpha;
    raw[7] = kind;
    if kind != 1 {
        raw.extend([2, 0, 1, 0]);
    }
    raw.extend(bytes);
    block(0x2005, &raw)
}

fn compressed(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

fn child(name: &str, depth: u8, group: bool, visible: bool) -> Vec<u8> {
    let mut bytes = layer(u8::from(visible), name);
    bytes[8] = u8::from(group);
    bytes[10] = depth;
    bytes
}

#[test]
fn nested_groups_keep_editable_children_and_cel_indices_across_frames() -> Result<()> {
    let bytes = file(
        32,
        vec![
            vec![
                child("Hat", 0, true, true),
                child("Bow", 1, true, false),
                child("Red", 2, false, true),
                child("Trim", 1, false, true),
                child("Base", 0, false, true),
                cel(2, 0, 255, 0, &[255; 8]),
                cel(3, 0, 128, 0, &[90; 8]),
            ],
            vec![cel(3, 1, 255, 1, &[0, 0])],
        ],
    );
    let d = Drawing {
        layers: decode(&bytes)?,
    };
    assert_eq!(
        d.layers
            .iter()
            .map(|l| (l.0.as_str(), l.1))
            .collect::<Vec<_>>(),
        [("Hat/Bow/Red", false), ("Hat/Trim", true), ("Base", true)]
    );
    assert_eq!(d.layers[0].3.frames[0].pixels[&0], [255; 4]);
    assert_eq!(d.layers[1].3.frames[0].pixels[&0], [90, 90, 90, 45]);
    assert_eq!(d.layers[1].3.frames[1].pixels[&1], [90; 4]);
    assert_eq!(Drawing::decode(&d.encode())?, d);
    Ok(())
}

#[test]
fn rejects_bad_group_depth_group_cels_and_unsupported_compositing() {
    let root = child("a", 0, true, true);
    let image = child("b", 1, false, true);
    for chunks in [
        vec![image.clone()],
        vec![layer(1, "a"), image.clone()],
        vec![root.clone(), child("x", 2, false, true)],
        vec![root.clone(), image.clone(), cel(0, 0, 255, 0, &[0; 8])],
    ] {
        assert!(decode(&file(32, vec![chunks])).is_err());
    }
    let mut bytes = file(16, vec![vec![root, image]]);
    bytes[14] |= 2;
    assert!(decode(&bytes).is_err());
    bytes[128 + 16 + 18] = 255;
    assert!(decode(&bytes).is_ok());
    bytes[128 + 16 + 16] = 1;
    assert!(decode(&bytes).is_err());
}

#[test]
fn preserves_layers_timing_and_linked_cels_without_reusing_their_offsets_or_opacity() {
    let rgba = [10, 20, 30, 255, 1, 2, 3, 128];
    let bytes = file(
        32,
        vec![
            vec![
                layer(1, "Base"),
                layer(0, "Üpper"),
                cel(0, -1, 128, 2, &compressed(&rgba)),
                cel(1, 1, 255, 0, &rgba),
            ],
            vec![cel(0, 0, 255, 1, &[0, 0])],
            vec![cel(0, 1, 173, 1, &[1, 0])],
        ],
    );
    let data = decode(&bytes).unwrap();
    assert_eq!(data.len(), 2);
    let (name, visible, opacity, base) = &data[0];
    assert_eq!((name.as_str(), *visible, *opacity), ("Base", true, 100));
    assert_eq!(
        base.frames.iter().map(|f| f.ms).collect::<Vec<_>>(),
        [150, 240, 240]
    );
    assert_eq!(base.frames[0].pixels[&0], [1, 2, 3, 64]);
    assert_eq!(base.frames[1].pixels[&0], [10, 20, 30, 255]);
    assert_eq!(base.frames[1].pixels[&1], [1, 2, 3, 128]);
    assert_eq!(base.frames[2].pixels[&1], [10, 20, 30, 173]);
    let (name, visible, _, top) = &data[1];
    assert_eq!((name.as_str(), *visible), ("Üpper", false));
    assert_eq!(top.frames[0].pixels[&1], [10, 20, 30, 255]);
    assert!(top.frames[1].pixels.is_empty());
    assert_eq!(top.duration_ms(), base.duration_ms());
    let drawing = Drawing { layers: data };
    assert_eq!(Drawing::decode(&drawing.encode()).unwrap(), drawing);
    assert_eq!(drawing.composite(0).pixels[&0], [1, 2, 3, 25]);
    assert!(!drawing.composite(0).pixels.contains_key(&1));
}

#[test]
fn indexed_links_follow_palette_changes_while_transparent_indices_depend_on_background() {
    let mut legacy = vec![1, 0, 0, 0];
    legacy.extend([6, 7, 8, 1, 2, 3]);
    legacy.resize(4 + 3 * 256, 0);
    let mut palette = vec![0; 20];
    palette[0] = 2;
    palette[4] = 1;
    palette[8] = 1;
    palette.extend([1, 0, 9, 10, 11, 120, 1, 0, b'A']);
    let mut bytes = file(
        8,
        vec![
            vec![
                layer(9, "Background"),
                layer(1, "Sprite"),
                cel(0, 0, 255, 0, &[0, 1]),
                cel(1, 0, 255, 0, &[0, 1]),
                block(0x0004, &legacy),
            ],
            vec![
                cel(1, 0, 255, 1, &[0, 0]),
                block(0x2019, &palette),
                block(0x0004, &legacy),
            ],
        ],
    );
    bytes[14] = 0;
    let data = decode(&bytes).unwrap();
    assert_eq!(data[0].2, 255);
    assert_eq!(data[0].3.frames[0].pixels[&0], [6, 7, 8, 255]);
    assert_eq!(data[1].3.frames[0].pixels.len(), 1);
    assert_eq!(data[1].3.frames[0].pixels[&1], [1, 2, 3, 255]);
    assert_eq!(data[1].3.frames[1].pixels[&1], [9, 10, 11, 120]);
}

#[test]
fn grayscale_supports_alpha_and_malformed_lengths_fail() {
    let bytes = file(
        16,
        vec![vec![layer(1, "Gray"), cel(0, 0, 255, 0, &[7, 0, 99, 240])]],
    );
    let data = decode(&bytes).unwrap();
    let pixels = &data[0].3.frames[0].pixels;
    assert_eq!(pixels.len(), 1);
    assert_eq!(pixels[&1], [99, 99, 99, 240]);
    for len in 128..bytes.len() {
        let mut cut = bytes[..len].to_vec();
        cut[..4].copy_from_slice(&(len as u32).to_le_bytes());
        assert!(decode(&cut).is_err());
    }
}

#[test]
fn linked_frames_share_the_painted_pixel_limit() {
    let mut full = cel(0, 0, 255, 2, &compressed(&vec![255; 512 * 512 * 4]));
    full[22..26].copy_from_slice(&[0, 2, 0, 2]);
    let mut bytes = file(
        32,
        vec![
            vec![layer(1, "Base"), full],
            vec![cel(0, 511, 255, 1, &[0, 0])],
        ],
    );
    bytes[8..12].copy_from_slice(&[0, 2, 0, 2]);
    assert_eq!(
        decode(&bytes).unwrap_err().to_string(),
        "Too many Aseprite pixels"
    );
}

#[test]
fn rejects_bad_links_unsupported_features_and_truncated_or_oversized_cels() {
    let mut broken = compressed(&[0; 8]);
    broken.pop();
    let mut huge = cel(0, 0, 255, 2, &[]);
    huge[22..26].fill(255);
    let mut offset = cel(0, 0, 255, 0, &[0; 8]);
    offset[15] = 1;
    for invalid in [
        cel(0, 0, 255, 1, &[0, 0]),
        cel(1, 0, 255, 0, &[0; 8]),
        cel(0, 0, 255, 3, &[]),
        cel(0, 0, 255, 0, &[0; 7]),
        cel(0, 0, 255, 2, &broken),
        cel(0, 0, 255, 2, &compressed(&[0; 8192])),
        huge,
        offset,
    ] {
        assert!(decode(&file(32, vec![vec![layer(1, "Base"), invalid]])).is_err());
    }
    let mut blend = layer(1, "Blend");
    blend[16] = 12;
    let mut tiles = layer(1, "Tiles");
    tiles[8] = 2;
    for bad in [vec![blend], vec![tiles], vec![layer(1, "Layer"); 33]] {
        assert!(decode(&file(32, vec![bad])).is_err());
    }
}

fn styled(name: &str, depth: u8, group: bool, mode: u8, opacity: u8) -> Vec<u8> {
    let mut bytes = child(name, depth, group, true);
    bytes[16] = mode;
    bytes[18] = opacity;
    bytes
}

const BOTTOM: [u8; 8] = [32, 140, 220, 255, 10, 250, 130, 120];
const TOP: [u8; 8] = [230, 110, 70, 255, 200, 40, 120, 199];

#[test]
fn blend_modes_match_aseprite_over_opaque_and_translucent_pixels() -> Result<()> {
    for (mode, opaque, translucent) in [
        (1, [29, 60, 60, 255], [65, 65, 87, 225]),
        (2, [233, 190, 230, 255], [178, 188, 162, 225]),
        (3, [58, 124, 204, 255], [69, 187, 123, 225]),
        (4, [32, 110, 70, 255], [66, 65, 122, 225]),
        (5, [230, 140, 220, 255], [178, 188, 127, 225]),
        (6, [255, 246, 255, 255], [87, 191, 195, 225]),
        (7, [8, 0, 127, 255], [61, 173, 51, 225]),
        (8, [211, 121, 121, 255], [147, 87, 122, 225]),
        (9, [77, 131, 206, 255], [75, 187, 125, 225]),
        (10, [198, 30, 150, 255], [172, 165, 57, 225]),
        (11, [204, 130, 170, 255], [174, 166, 126, 225]),
        (16, [255, 250, 255, 255], [183, 191, 198, 225]),
        (17, [0, 30, 150, 255], [61, 165, 57, 225]),
        (18, [35, 255, 255, 255], [68, 191, 201, 225]),
    ] {
        let chunks = vec![
            styled("Base", 0, false, 0, 255),
            styled("Shade", 0, false, mode, 255),
            styled("Trim", 0, false, 0, 255),
            cel(0, 0, 255, 0, &BOTTOM),
            cel(1, 0, 255, 0, &TOP),
        ];
        let drawing = Drawing {
            layers: decode(&file(32, vec![chunks]))?,
        };
        assert_eq!(drawing.layers.len(), 4);
        assert!(!drawing.layers[0].1 && !drawing.layers[1].1);
        assert_eq!(
            drawing.layers[1].3.frames[0].pixels[&1],
            [200, 40, 120, 199]
        );
        assert_eq!(drawing.layers[2].0, "[Merged] Shade");
        assert!(drawing.layers[3].1);
        let pixels = drawing.composite(0).pixels;
        assert_eq!(pixels[&0], opaque, "mode {mode}");
        assert_eq!(pixels[&1], translucent, "mode {mode}");
    }
    Ok(())
}

#[test]
fn group_opacity_is_applied_after_blending_and_isolated_from_the_backdrop() -> Result<()> {
    for (blend, expected) in [(0, [165, 101, 129, 217]), (1, [159, 47, 105, 217])] {
        let chunks = vec![
            styled("Base", 0, false, 0, 255),
            styled("Tint", 0, true, blend, 128),
            styled("Body", 1, false, 0, 255),
            styled("Glint", 1, false, 2, 202),
            child("Hidden", 1, false, false),
            cel(0, 0, 255, 0, &TOP),
            cel(2, 0, 255, 0, &BOTTOM),
            cel(3, 0, 136, 0, &TOP),
            cel(4, 0, 255, 0, &[255; 8]),
        ];
        let mut bytes = file(32, vec![chunks, vec![cel(2, 1, 255, 1, &[0, 0])]]);
        bytes[14] |= 2;
        let drawing = Drawing {
            layers: decode(&bytes)?,
        };
        assert_eq!(drawing.layers.len(), 5);
        assert_eq!(drawing.layers[0].1, blend == 0);
        assert_eq!(drawing.layers[4].2, if blend == 0 { 128 } else { 255 });
        assert_eq!(drawing.layers[4].3.frames[1].ms, 240);
        assert_eq!(drawing.layers[3].3.frames[0].pixels[&0], [255; 4]);
        assert_eq!(drawing.composite(0).pixels[&1], expected);
        assert_eq!(drawing.composite(1).pixels[&1], [32, 140, 220, 128]);
        assert_eq!(Drawing::decode(&drawing.encode())?, drawing);
    }
    Ok(())
}

#[test]
fn nested_opacity_ignores_legacy_group_fields_and_keeps_adjacent_groups_separate() -> Result<()> {
    let chunks = vec![
        styled("A", 0, true, 0, 192),
        styled("Child", 1, true, 0, 128),
        styled("Body", 2, false, 0, 255),
        styled("B", 0, true, 0, 80),
        styled("Trim", 1, false, 0, 255),
        cel(2, -1, 255, 0, &[255; 8]),
        cel(4, 1, 255, 0, &BOTTOM),
    ];
    let mut bytes = file(32, vec![chunks]);
    assert_eq!(decode(&bytes)?.len(), 2);
    bytes[14] |= 2;
    let d = Drawing {
        layers: decode(&bytes)?,
    };
    assert_eq!(d.layers.len(), 4);
    assert_eq!(d.layers[0].0, "A/Child/Body");
    assert_eq!(d.layers[2].0, "B/Trim");
    assert_eq!(d.composite(0).pixels[&0], [255, 255, 255, 96]);
    assert_eq!(d.composite(0).pixels[&1], [32, 140, 220, 80]);
    Ok(())
}

#[test]
fn retaining_blend_sources_cannot_exceed_drawing_limits() {
    let mut chunks = vec![layer(1, "Base"); MAX_LAYERS - 1];
    chunks.push(styled("Light", 0, false, 2, 255));
    let err = decode(&file(32, vec![chunks])).unwrap_err();
    assert!(err.to_string().contains("Too many layers"));
    let mut full = cel(0, 0, 255, 2, &compressed(&vec![255; 512 * 512 * 4]));
    full[22..26].copy_from_slice(&[0, 2, 0, 2]);
    let mut bytes = file(32, vec![vec![styled("Light", 0, false, 2, 255), full]]);
    bytes[8..12].copy_from_slice(&[0, 2, 0, 2]);
    let err = decode(&bytes).unwrap_err();
    assert!(err.to_string().contains("Too many pixels"));
}
