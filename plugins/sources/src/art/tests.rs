use super::*;
use pixel_core::{Canvas, Layer, Registry, Scene};

const WHITE: [u8; 4] = [255; 4];
const RED: [u8; 4] = [250, 0, 0, 255];
const GREEN: [u8; 4] = [0, 240, 0, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

#[test]
fn palette_round_trip_preserves_black_and_sorts_sparse_entries() -> Result<()> {
    let data = json!({
        "size": [3, 2], "colors": ["#000000", "#fa0000"],
        "frames": [[140, [[0, 0], [4, 1]]], [280, [[5, 1]]]]
    });
    let clip = Clip::decode(&data)?;
    assert_eq!(
        clip.frames[0].pixels,
        BTreeMap::from([(0, BLACK), (4, RED)])
    );
    assert_eq!(clip.frames[1].pixels, BTreeMap::from([(5, RED)]));
    assert_eq!(clip.pixel_count(), 3);
    assert_eq!(clip.encode(), data);
    assert_eq!(Clip::decode(&Value::String(normalize(&data)?))?, clip);
    let legacy = json!({
        "size": [3, 2], "colors": ["#FA0000", "#000000", "#FFFFFF"],
        "frames": [[-100, [[4, 2], [-1, 80], [6, 20], ["0", 1], [4, 0]]], [50000, [[5, 0]]]]
    });
    let mut expected = data;
    expected["frames"][0][0] = json!(50);
    expected["frames"][1][0] = json!(30_000);
    assert_eq!(
        normalize(&Value::String(legacy.to_string()))?,
        expected.to_string()
    );
    assert_eq!(
        Clip::decode(&json!({
            "size": [3, 2],
            "colors": [],
            "frames": []
        }))?,
        Clip::blank(3, 2)
    );
    Ok(())
}

#[test]
fn invalid_shapes_palette_indices_and_excess_frames_fail_before_playback() {
    let descriptor = descriptor();
    for data in [
        json!("invalid"),
        json!({"size": [0, 1], "colors": [], "frames": []}),
        json!({"size": [1, 513], "colors": [], "frames": []}),
        json!({"size": [1, 1, 1], "colors": [], "frames": []}),
        json!({"size": [1, 1], "colors": ["#12345g"], "frames": []}),
        json!({"size": [1, 1], "colors": ["#00è00"], "frames": []}),
        json!({"size": [1, 1], "colors": [], "frames": [[200, [[0, 0]]]]}),
        json!({"size": [1, 1], "colors": ["#000000"], "frames": [[200, [[0, -1]]]]}),
        json!({"size": [1, 1], "colors": [], "frames": [[200, [[0]]]]}),
        json!({"size": [1, 1], "colors": [], "frames": vec![json!([200, []]);MAX_FRAMES+1]}),
    ] {
        assert!(Clip::decode(&data).is_err());
        assert!((descriptor.prepare)(&json!({"clip": data}), (1, 1)).is_err());
    }
    let mut oversized = json!({"size": [1, 1], "colors": [], "frames": [[200, []]]});
    oversized["frames"][0][1] = Value::Array(vec![Value::Null; MAX_PIXELS + 1]);
    assert_eq!(
        Clip::decode(&oversized).unwrap_err().to_string(),
        "Too many pixel art entries"
    );
    assert!((descriptor.prepare)(&descriptor.defaults, (u32::MAX, 1)).is_err());
}

#[test]
fn sparse_move_overlaps_clamps_and_only_replaces_painted_destinations() {
    let mut clip = Clip::blank(5, 2);
    clip.frames[0].pixels =
        BTreeMap::from([(0, WHITE), (1, RED), (3, GREEN), (8, WHITE), (9, WHITE)]);
    let box1 = clip.move_selection(0, [0, 0, 4, 1], 1, 0);
    assert_eq!(box1, [1, 0, 5, 1]);
    assert_eq!(
        clip.frames[0].pixels,
        BTreeMap::from([(1, WHITE), (2, RED), (4, GREEN), (8, WHITE), (9, WHITE)])
    );
    let box2 = clip.move_selection(0, box1, i32::MAX, i32::MAX);
    assert_eq!(box2, [1, 1, 5, 2]);
    assert_eq!(
        clip.frames[0].pixels,
        BTreeMap::from([(6, WHITE), (7, RED), (8, WHITE), (9, GREEN)])
    );
    assert_eq!(
        clip.move_selection(0, box2, i32::MIN, i32::MIN),
        [0, 0, 4, 1]
    );
    assert_eq!(
        clip.frames[0].pixels,
        BTreeMap::from([(0, WHITE), (1, RED), (2, WHITE), (3, GREEN)])
    );
}

#[test]
fn split_preserves_other_frames_and_crops_rebase_every_frame() -> Result<()> {
    let mut clip = Clip::decode(&json!({
        "size": [8, 5], "colors": ["#ffffff", "#fa0000", "#00f000"],
        "frames": [[140, [[9, 0], [11, 1], [18, 2]]], [280, [[9, 2]]]]
    }))?;
    let crop = clip.crop([1, 1, 4, 3]);
    assert_eq!((crop.width, crop.height), (3, 2));
    assert_eq!(
        crop.frames[0].pixels,
        BTreeMap::from([(0, WHITE), (2, RED), (4, GREEN)])
    );
    assert_eq!(crop.frames[1].pixels, BTreeMap::from([(0, GREEN)]));
    assert_eq!(crop.duration_ms(), 420);
    let moved = clip.move_selection(0, [1, 1, 4, 2], 1, 1);
    let split = clip.split(0, moved).unwrap();
    assert_eq!((split.width, split.height), (8, 5));
    assert_eq!(
        split.frames[0].pixels,
        BTreeMap::from([(18, WHITE), (20, RED)])
    );
    assert!(split.frames[1].pixels.is_empty());
    assert_eq!(split.frames[1].ms, 280);
    assert!(clip.frames[0].pixels.is_empty());
    assert_eq!(clip.frames[1].pixels, BTreeMap::from([(9, GREEN)]));
    assert!(clip.split(0, moved).is_none());
    assert_eq!(Clip::decode(&split.encode())?, split);
    Ok(())
}

#[test]
fn copy_merges_into_next_or_appends_only_selected_pixels_with_same_delay() {
    let mut clip = Clip::blank(3, 1);
    clip.frames[0].pixels = BTreeMap::from([(0, GREEN), (2, RED)]);
    clip.frames.push(Frame {
        ms: 310,
        pixels: BTreeMap::from([(0, WHITE), (1, WHITE)]),
    });
    assert!(clip.copy_next(0, [0, 0, 2, 1]));
    assert_eq!(
        clip.frames[1].pixels,
        BTreeMap::from([(0, GREEN), (1, WHITE)])
    );
    assert_eq!(clip.frames[1].ms, 310);
    assert!(clip.copy_next(1, [0, 0, 1, 1]));
    assert_eq!(clip.frames[2].ms, 310);
    assert_eq!(clip.frames[2].pixels, BTreeMap::from([(0, GREEN)]));
    assert!(!clip.copy_next(2, [1, 0, 3, 1]));
    assert_eq!(clip.frames.len(), 3);
}

#[test]
fn tweens_use_the_original_frame_and_round_half_to_even_after_clamping() {
    let mut clip = Clip::blank(8, 2);
    clip.frames[0] = Frame {
        ms: 140,
        pixels: BTreeMap::from([(1, WHITE), (12, RED)]),
    };
    clip.frames.push(Frame::default());
    let area = clip.tween(0, [1, 0, 2, 1], i32::MAX, 0, 3);
    assert_eq!(area, [7, 0, 8, 1]);
    assert_eq!(clip.frames.len(), 6);
    for (f, p) in clip.frames.iter().zip([1, 3, 4, 5, 7]) {
        assert_eq!(f.ms, 140);
        assert_eq!(f.pixels, BTreeMap::from([(p, WHITE), (12, RED)]));
    }
    assert_eq!(clip.frames[5], Frame::default());
    assert_eq!(clip.tween(4, area, -6, 0, usize::MAX), [1, 0, 2, 1]);
    assert_eq!(clip.frames.len(), 6 + MAX_TWEEN + 1);
}

#[test]
fn frame_and_pixel_budgets_reject_edits_atomically() {
    let mut clip = Clip::blank(512, 512);
    clip.frames.resize(MAX_FRAMES, Frame::default());
    clip.frames[MAX_FRAMES - 1].pixels.insert(0, RED);
    let area = [0, 0, 1, 1];
    let old = clip.clone();
    assert!(!clip.copy_next(MAX_FRAMES - 1, area));
    assert_eq!(clip.tween(MAX_FRAMES - 1, area, 2, 0, 1), area);
    assert_eq!(clip, old);
    clip.frames.truncate(1);
    clip.frames[0].pixels = (0..5000).map(|p| (p, WHITE)).collect();
    let old = clip.clone();
    assert_eq!(clip.tween(0, area, 2, 0, MAX_TWEEN), area);
    assert_eq!(clip, old);
}

#[test]
fn playback_matches_editor_at_boundaries_for_loop_and_hold() -> Result<()> {
    let clip = Clip::decode(&json!({
        "size": [2, 1], "colors": ["#000000", "#fa0000"],
        "frames": [[150, [[0, 0]]], [300, [[1, 1]]]]
    }))?;
    let descriptor = descriptor();
    let looping = (descriptor.prepare)(&json!({"clip": clip.encode()}), (2, 1))?;
    let once = (descriptor.prepare)(
        &json!({"clip": normalize(&clip.encode())?, "repeat": false}),
        (2, 1),
    )?;
    assert_eq!(looping.loop_duration_ms(), Some(450));
    assert_eq!(once.duration_ms(), Some(450));
    assert_eq!(once.loop_duration_ms(), None);
    assert!(looping.animated() && !looping.always_opaque() && !looping.requires_live_input());
    let expected = [[[0, 0, 0, 255], [0; 4]], [[0; 4], [250, 0, 0, 255]]];
    for (time, repeated, held) in [
        (0, 0, 0),
        (149, 0, 0),
        (150, 1, 1),
        (449, 1, 1),
        (450, 0, 1),
        (599, 0, 1),
        (600, 1, 1),
    ] {
        for (repeat, source, index) in [(true, &looping, repeated), (false, &once, held)] {
            let mut pixels = [[255; 4]; 2];
            source.paint(time, &mut pixels);
            assert_eq!(pixels, expected[index]);
            assert_eq!(clip.frame_index(time, repeat), index);
        }
    }
    let mut pixels = [[0; 4]; 2];
    once.paint(u64::MAX, &mut pixels);
    assert_eq!(pixels, expected[1]);
    Ok(())
}

#[test]
fn nearest_sampling_uses_destination_centers_and_preserves_layer_transparency() -> Result<()> {
    let mut registry = Registry::default();
    crate::register(&mut registry)?;
    let mut clip = Clip::blank(2, 2);
    clip.frames[0].pixels = BTreeMap::from([(0, RED), (2, GREEN), (3, BLACK)]);
    let backdrop = Layer::new("solid", json!({"color": &WHITE[..3]}));
    let layer = Layer::new("pixel-art", json!({"clip": clip.encode()}));
    let scene = Scene {
        name: "Art".into(),
        layers: vec![backdrop, layer],
    };
    let mut canvas = Canvas::default();
    scene.prepare(&registry, (3, 3))?.render(0, &mut canvas);
    let expected = [RED, WHITE, WHITE, GREEN, BLACK, BLACK, GREEN, BLACK, BLACK];
    assert_eq!(canvas.rgb, expected.map(|[r, g, b, _]| [r, g, b]));
    scene.prepare(&registry, (1, 1))?.render(0, &mut canvas);
    assert_eq!(canvas.rgb, [[0; 3]]);
    let settings = json!({"clip": clip.encode()});
    let enlarged = (descriptor().prepare)(&settings, (1024, 1024))?;
    assert!(enlarged.retained_bytes() > 0 && enlarged.retained_bytes() < 1024);
    assert!(!enlarged.animated());
    assert_eq!(enlarged.duration_ms(), None);
    Ok(())
}

#[test]
fn rgba_palette_normalizes_opaque_colors_and_keeps_transparent_pixels_editable() -> Result<()> {
    let data = json!({
        "size": [3, 1], "colors": ["#AABBCCff", "#AABBCC80", "#01020300"],
        "frames": [[140, [[0, 0], [1, 1], [2, 2]]]]
    });
    let legacy = Drawing::decode(&Value::String(data.to_string()))?;
    assert_eq!(legacy.layers.len(), 1);
    assert_eq!(legacy.pixel_count(), 3);
    let saved: Value = serde_json::from_str(&normalize(&data)?)?;
    assert_eq!(
        saved["colors"],
        json!(["#aabbcc", "#aabbcc80", "#01020300"])
    );
    assert_eq!(Drawing::decode(&saved)?, legacy);
    let mut clip = Clip::decode(&data)?;
    assert_eq!(clip.frames[0].pixels[&2], [1, 2, 3, 0]);
    assert_eq!(
        clip.split(0, [1, 0, 2, 1]).unwrap().frames[0].pixels[&1],
        [170, 187, 204, 128]
    );
    assert!(!legacy.composite(0).pixels.contains_key(&2));
    for bad in ["#1122334", "#112233445", "#112233é", "#112233gg"] {
        let mut malformed = data.clone();
        malformed["colors"][0] = json!(bad);
        assert!(normalize(&malformed).is_err());
    }
    Ok(())
}

#[test]
fn layered_playback_blends_straight_alpha_and_scales_once_over_a_backdrop() -> Result<()> {
    let mut base = Clip::blank(3, 1);
    base.frames[0].pixels = BTreeMap::from([(0, [255, 0, 0, 128]), (1, WHITE)]);
    base.frames.push(Frame {
        ms: 310,
        pixels: BTreeMap::from([(2, RED)]),
    });
    let mut top = base.clone();
    top.frames[0].pixels =
        BTreeMap::from([(0, [0, 0, 255, 128]), (1, BLACK), (2, [0, 255, 0, 128])]);
    top.frames[1].pixels.clear();
    let mut hidden = base.clone();
    hidden.frames[0].pixels.insert(0, WHITE);
    let drawing = Drawing {
        layers: vec![
            ("Base".into(), true, 255, base),
            ("Sky".into(), true, 128, top),
            ("Hidden".into(), false, 255, hidden.clone()),
            ("Zero".into(), true, 0, hidden),
        ],
    };
    let encoded = drawing.encode();
    let serialized = Value::String(normalize(&encoded)?);
    assert_eq!(Drawing::decode(&serialized)?, drawing);
    let flat = drawing.flatten();
    assert_eq!(Clip::decode(&serialized)?, flat);
    assert_eq!(flat.frames[0], drawing.composite(0));
    assert_eq!(
        flat.frames[0].pixels,
        BTreeMap::from([
            (0, [153, 0, 102, 160]),
            (1, [127, 127, 127, 255]),
            (2, [0, 255, 0, 64]),
        ])
    );
    assert_eq!(flat.frames[1].pixels, BTreeMap::from([(2, RED)]));
    let settings = json!({"clip": serialized});
    let source = (descriptor().prepare)(&settings, (6, 1))?;
    assert_eq!(source.loop_duration_ms(), Some(510));
    let mut pixels = [[0; 4]; 6];
    source.paint(199, &mut pixels);
    assert_eq!(
        pixels,
        std::array::from_fn(|i| flat.frames[0].pixels[&(i as u32 / 2)])
    );
    source.paint(200, &mut pixels);
    assert_eq!(pixels, [[0; 4], [0; 4], [0; 4], [0; 4], RED, RED]);
    let mut registry = Registry::default();
    crate::register(&mut registry)?;
    let scene = Scene {
        name: "Layered art".into(),
        layers: vec![
            Layer::new("solid", json!({"color": [255, 255, 255]})),
            Layer::new("pixel-art", settings),
        ],
    };
    let mut canvas = Canvas::default();
    scene.prepare(&registry, (3, 1))?.render(0, &mut canvas);
    assert_eq!(canvas.rgb, [[191, 95, 159], [127; 3], [191, 255, 191]]);
    Ok(())
}

#[test]
fn layered_decode_checks_all_layers_including_invisible_and_repeated_entries() -> Result<()> {
    let mut clip = Clip::blank(1, 1);
    clip.frames[0].pixels.insert(0, WHITE);
    let drawing = Drawing {
        layers: vec![("A".into(), false, 240, clip); MAX_LAYERS],
    };
    assert_eq!(Drawing::decode(&drawing.encode())?, drawing);
    let mut data = drawing.encode();
    data["layers"].as_array_mut().unwrap().push(Value::Null);
    assert!(Drawing::decode(&data).is_err());
    assert!(Drawing::decode(&json!({"layers": []})).is_err());
    for (field, invalid) in [
        ("visible", json!(1)),
        ("opacity", json!(256)),
        ("name", json!(null)),
    ] {
        let mut data = drawing.encode();
        data["layers"][1][field] = invalid;
        assert!(Drawing::decode(&data).is_err());
    }
    let mut size = drawing.encode();
    size["layers"][1]["clip"]["size"] = json!([1, 2]);
    let mut timing = drawing.encode();
    timing["layers"][1]["clip"]["frames"][0][0] = json!(220);
    let mut more = drawing.encode();
    more["layers"][1]["clip"]["frames"]
        .as_array_mut()
        .unwrap()
        .push(json!([200, []]));
    for invalid in [size, timing, more] {
        assert!(normalize(&invalid).is_err());
        assert!((descriptor().prepare)(&json!({"clip": invalid}), (1, 1)).is_err());
    }
    let mut excess = drawing.encode();
    excess["layers"][1]["clip"]["frames"][0][1] = Value::Array(vec![Value::Null; MAX_PIXELS]);
    assert_eq!(
        Drawing::decode(&excess).unwrap_err().to_string(),
        "Too many pixel art entries"
    );
    Ok(())
}
