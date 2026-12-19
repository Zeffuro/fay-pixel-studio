use super::*;
use anyhow::Result;
use pixel_core::{Canvas, Registry};
use serde_json::json;

#[test]
fn angled_preview_points_map_back_to_the_same_source_pixel() {
    let size = (64, 16);
    let mut layer = Layer {
        origin: [12, 3],
        size: Some((10, 4)),
        angle: 45.,
        ..Default::default()
    };
    let shape = LayerBox::new(&layer, size);
    let stage = |x, y| shape.center() + rotate(vec2(x, y), shape.angle);
    let point = stage(3., -1.);
    let local = rotate(point - shape.center(), -shape.angle);
    assert!((local - vec2(3., -1.)).length() < 0.00001);
    assert!(layer.contains(size, point.x, point.y));
    let outside = stage(0., 3.);
    assert!(!layer.contains(size, outside.x, outside.y));

    layer.crop = [8, 1, 1, 2];
    for (x, y, inside) in [(3.5, -0.5, true), (2.5, -0.5, false), (3.5, 0.5, false)] {
        let p = stage(x, y);
        assert_eq!(layer.contains(size, p.x, p.y), inside);
    }
}

#[test]
fn rotated_oversized_layer_crops_in_source_pixels_about_the_original_center() {
    let size = (64, 16);
    let mut layer = Layer {
        origin: [-50, -20],
        size: Some((200, 100)),
        angle: 30.,
        ..Default::default()
    };
    let start = LayerBox::new(&layer, size);
    let stage = |x| start.center() + rotate(vec2(x, 0.), start.angle);
    let press = stage(-100.);
    let edge = start.edge(press, 1., true).unwrap();
    assert_eq!(edge, [-1, 0]);
    let drag = Drag {
        press,
        start,
        handle: Handle::Crop(edge),
        scale: 1.,
        index: 0,
    };
    drag.apply(&mut layer, stage(-62.), false);
    assert_eq!(layer.crop, [38, 0, 0, 0]);
    assert_eq!(LayerBox::new(&layer, size).center(), start.center());
    for (x, inside) in [(-80., false), (-60., true)] {
        let p = stage(x);
        assert_eq!(layer.contains(size, p.x, p.y), inside);
    }
}

fn render(layers: &[Layer], size: (u32, u32)) -> Result<Vec<[u8; 3]>> {
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    let scene = Scene {
        name: "Preview".into(),
        layers: layers.to_vec(),
    };
    let mut canvas = Canvas::default();
    scene.prepare(&registry, size)?.render(0, &mut canvas);
    Ok(canvas.rgb)
}

#[test]
fn asymmetric_crop_clips_in_place_and_agrees_with_hit_testing() -> Result<()> {
    let layer = Layer {
        crop: [3, 1, 2, 1],
        ..Layer::new("solid", json!({"color": [255, 0, 0]}))
    };
    let size = (8, 4);
    let pixels = render(std::slice::from_ref(&layer), size)?;
    for (i, pixel) in pixels.into_iter().enumerate() {
        let (x, y) = (i % 8, i / 8);
        let inside = (3..6).contains(&x) && (1..3).contains(&y);
        assert_eq!(pixel, if inside { [255, 0, 0] } else { [0; 3] });
        assert_eq!(layer.contains(size, x as f32 + 0.5, y as f32 + 0.5), inside);
    }
    Ok(())
}

#[test]
fn placed_png_respects_alpha_opacity_stacking_and_visibility() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("alpha.png");
    let mut asset = image::RgbaImage::new(4, 4);
    asset.put_pixel(1, 1, image::Rgba([255, 0, 0, 255]));
    asset.save(&path)?;
    let mut layers = [
        Layer::new("solid", json!({"color": [0, 0, 255]})),
        Layer {
            origin: [2, 1],
            size: Some((4, 4)),
            opacity: 50,
            ..Layer::new("media", json!({"path": path}))
        },
    ];
    let blue = [[0, 0, 255]; 64];
    let mut expected = blue;
    expected[2 * 8 + 3] = [127, 0, 128];
    assert_eq!(render(&layers, (8, 8))?, expected);
    layers[1].visible = false;
    assert_eq!(render(&layers, (8, 8))?, blue);
    layers[1].visible = true;
    layers.reverse();
    assert_eq!(render(&layers, (8, 8))?, blue);
    Ok(())
}
