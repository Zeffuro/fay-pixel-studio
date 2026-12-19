use crate::{
    color, field,
    text::{Lettering, Strip, outline_and_shadow},
};
use anyhow::Result;
use pixel_core::{Control, Descriptor, Source};
use serde_json::{Value, json};

pub(super) fn descriptor() -> Descriptor {
    outline_and_shadow(Descriptor {
        id: "solid",
        title: "sources-solid",
        defaults: json!({
            "color": [26, 38, 67],
            "shape": "rectangle",
            "outline_only": false,
            "stroke": 1
        }),
        fields: vec![
            field(
                "shape",
                "sources-shape",
                Control::Choice(&[
                    ("rectangle", "sources-rectangle"),
                    ("rounded", "sources-rounded"),
                    ("circle", "sources-circle"),
                    ("ellipse", "sources-ellipse"),
                    ("diamond", "sources-diamond"),
                    ("triangle", "sources-triangle"),
                    ("pentagon", "sources-pentagon"),
                    ("hexagon", "sources-hexagon"),
                    ("octagon", "sources-octagon"),
                    ("heart", "sources-heart"),
                    ("star", "sources-star"),
                    ("plus", "sources-plus"),
                    ("cross", "sources-cross"),
                    ("arrow", "sources-arrow"),
                    ("chevron", "sources-chevron"),
                ]),
            ),
            field("color", "sources-color", Control::Color),
            field("outline_only", "sources-outline-only", Control::Toggle),
            field("stroke", "sources-stroke-width", Control::Number(1, 128)),
        ],
        prepare,
    })
}

struct Solid {
    pixel: [u8; 4],
    mask: Vec<u8>,
}

pub(super) fn lamp_descriptor() -> Descriptor {
    Descriptor {
        id: "lamp",
        title: "sources-lamp",
        defaults: json!({
            "custom": false,
            "kelvin": 4000,
            "brightness": 65,
            "color": [255, 255, 255]
        }),
        fields: vec![
            field("custom", "sources-lamp-custom", Control::Toggle),
            field("kelvin", "sources-kelvin", Control::Number(1800, 10000)),
            field("color", "sources-color", Control::Color),
            field(
                "brightness",
                "sources-lamp-brightness",
                Control::Number(0, 100),
            ),
        ],
        prepare: |settings, size| {
            pixel_core::validate_size(size)?;
            let rgb = if settings["custom"] == true {
                color(&settings["color"], [255; 3]).map(f64::from)
            } else {
                white_light(
                    settings["kelvin"]
                        .as_i64()
                        .unwrap_or(4000)
                        .clamp(1800, 10000),
                )
            };
            let brightness = settings["brightness"].as_i64().unwrap_or(65).clamp(0, 100) as f64;
            let [r, g, b] =
                rgb.map(|c| (c.clamp(0., 255.) * brightness / 100.).round_ties_even() as u8);
            Ok(Box::new(Solid {
                pixel: [r, g, b, 255],
                mask: Vec::new(),
            }))
        },
    }
}

fn white_light(kelvin: i64) -> [f64; 3] {
    let t = kelvin as f64 / 100.;
    if t <= 66. {
        let blue = if t <= 19. {
            0.
        } else {
            138.52 * (t - 10.).ln() - 305.04
        };
        [255., 99.47 * t.ln() - 161.12, blue]
    } else {
        [
            329.70 * (t - 60.).powf(-0.1332),
            288.12 * (t - 60.).powf(-0.07551),
            255.,
        ]
    }
}

fn prepare(settings: &Value, size: (u32, u32)) -> Result<Box<dyn Source>> {
    pixel_core::validate_size(size)?;
    let [r, g, b] = color(&settings["color"], [26, 38, 67]);
    let mut solid = Solid {
        pixel: [r, g, b, 255],
        mask: Vec::new(),
    };
    let shape = settings["shape"].as_str().unwrap_or("rectangle");
    let hollow = settings["outline_only"] == true;
    let style = (settings["shadow"] == true || settings["outline"].as_u64().unwrap_or(0) > 0)
        .then(|| Lettering::new(settings, [r, g, b]));
    if style.is_none() && !hollow && shape == "rectangle" {
        return Ok(Box::new(solid));
    }
    let [horizontal, vertical] = style.as_ref().map(Lettering::padding).unwrap_or_default();
    let (w, x) = fit(size.0, horizontal);
    let (h, y) = fit(size.1, vertical);
    solid.mask.reserve_exact((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            solid
                .mask
                .push(if contains(shape, x, y, w, h) { 255 } else { 0 });
        }
    }
    if hollow {
        let stroke = settings["stroke"].as_u64().unwrap_or(1).clamp(1, 128) as usize;
        outline_mask(&mut solid.mask, w as usize, stroke);
    }
    let Some(ink) = style else {
        return Ok(Box::new(solid));
    };
    if !solid.mask.contains(&255) {
        solid.mask[((h / 2) * w + w / 2) as usize] = 255;
    }
    let mut strip = Strip {
        width: w as i32,
        height: h as i32,
        mask: solid.mask,
    };
    let style = ink.prepare(&mut strip);
    let mut pixels = vec![[0; 4]; (size.0 * size.1) as usize];
    style.paint(&strip, &mut pixels, size, (x, y));
    Ok(Box::new(pixel_core::StillImage(pixels)))
}

fn fit(length: u32, (before, after): (i32, i32)) -> (u32, i32) {
    // On tiny layers let the effects clip before the shape itself disappears.
    let padding = before + after;
    let available = padding.min(length as i32 - 1);
    (
        length - available as u32,
        available * before / padding.max(1) - before,
    )
}

fn contains(shape: &str, x: u32, y: u32, w: u32, h: u32) -> bool {
    let dx = f64::from((2 * x + 1).abs_diff(w));
    let dy = f64::from((2 * y + 1).abs_diff(h));
    let u = dx / f64::from(w);
    let v = (f64::from(y) + 0.5) / f64::from(h);
    let vertical = dy / f64::from(h);
    match shape {
        "rounded" => {
            let radius = f64::from(w.min(h)) * 0.5;
            let x = (dx - f64::from(w) + radius).max(0.0);
            let y = (dy - f64::from(h) + radius).max(0.0);
            x * x + y * y <= radius * radius
        }
        "circle" => dx * dx + dy * dy <= f64::from(w.min(h)).powi(2),
        "ellipse" => u * u + vertical * vertical <= 1.0,
        "diamond" => u + vertical <= 1.0,
        "triangle" => u <= v + 0.5 / f64::from(h),
        "pentagon" if v < 0.38 => u <= v / 0.38,
        "pentagon" => u <= 1.0 - (v - 0.38) * 0.62,
        "hexagon" => u + 0.5 * vertical <= 1.0,
        "octagon" => u + vertical <= std::f64::consts::SQRT_2,
        "plus" => u <= 0.3 || vertical <= 0.3,
        "cross" => (u - vertical).abs() <= 0.3,
        "arrow" if v < 0.5 => u <= 2.0 * v,
        "arrow" => u <= 0.3,
        "chevron" => (0.0..=0.4).contains(&(v - 0.6 * u)),
        "heart" if v < 0.3 => (2.0 * u - 1.0).powi(2) + (v / 0.3 - 1.0).powi(2) <= 1.0,
        "heart" => u <= 1.0 - ((v - 0.3) / 0.7).powi(2),
        "star" if v < 0.36 => u <= 0.25 * v / 0.36,
        "star" if v < 0.60 => u <= 1.0 - 0.57 * (v - 0.36) / 0.24,
        "star" => u <= 0.43 + 0.20 * (v - 0.60) / 0.40 && u >= 0.63 * (v - 0.76) / 0.24,
        _ => true,
    }
}

fn outline_mask(mask: &mut [u8], width: usize, stroke: usize) {
    fn mark<'a>(pixels: impl Iterator<Item = &'a mut u8>, stroke: usize) {
        let mut depth = 0;
        for pixel in pixels {
            if *pixel == 0 {
                depth = 0;
            } else {
                depth += 1;
                if depth <= stroke {
                    *pixel = 2;
                }
            }
        }
    }
    for row in mask.chunks_exact_mut(width) {
        mark(row.iter_mut(), stroke);
        mark(row.iter_mut().rev(), stroke);
    }
    for x in 0..width {
        mark(mask[x..].iter_mut().step_by(width), stroke);
        mark(mask[x..].iter_mut().step_by(width).rev(), stroke);
    }
    for pixel in mask {
        *pixel = if *pixel == 2 { 255 } else { 0 };
    }
}

impl Source for Solid {
    fn always_opaque(&self) -> bool {
        self.mask.is_empty()
    }

    fn paint(&self, _: u64, pixels: &mut [[u8; 4]]) {
        if self.mask.is_empty() {
            pixels.fill(self.pixel);
        } else {
            for (pixel, &lit) in pixels.iter_mut().zip(&self.mask) {
                *pixel = if lit == 0 { [0; 4] } else { self.pixel };
            }
        }
    }

    fn animated(&self) -> bool {
        false
    }

    fn retained_bytes(&self) -> usize {
        self.mask.capacity()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_core::{Canvas, Layer, Registry, Scene};

    #[test]
    fn lamp_temperature_handles_both_transitions_and_clamps_before_dimming() {
        let lamp = lamp_descriptor();
        assert!((lamp.prepare)(&lamp.defaults, (0, 16)).is_err());
        for (kelvin, brightness, rgb) in [
            (-1, 120, [255, 126, 0]),
            (1900, 100, [255, 132, 0]),
            (2000, 100, [255, 137, 14]),
            (4000, 65, [166, 134, 108]),
            (6600, 100, [255, 255, 253]),
            (6601, 100, [255, 252, 255]),
            (6601, 50, [128, 126, 128]),
            (12000, 100, [202, 218, 255]),
            (4000, -1, [0; 3]),
        ] {
            let settings = json!({
                "kelvin": kelvin,
                "brightness": brightness,
                "color": [1, 2, 3]
            });
            let source = (lamp.prepare)(&settings, (16, 64)).unwrap();
            assert!(source.always_opaque() && !source.animated() && !source.requires_live_input());
            let mut pixels = [[0; 4]; 1024];
            source.paint(999, &mut pixels);
            assert!(
                pixels.iter().all(|p| p[..3] == rgb && p[3] == 255),
                "{kelvin}: {:?}",
                pixels[0]
            );
        }
    }

    #[test]
    fn lamp_custom_tint_ignores_kelvin_and_rounds_half_to_even() {
        let lamp = lamp_descriptor();
        for (settings, rgb) in [
            (json!({}), [166, 134, 108]),
            (
                json!({"custom": true, "brightness": 50, "color": [255, 64, 32]}),
                [128, 32, 16],
            ),
            (
                json!({
                    "custom": true,
                    "brightness": 50,
                    "kelvin": 1800,
                    "color": [1, 3, 5]
                }),
                [0, 2, 2],
            ),
            (json!({"custom": true, "color": [-1, 70, 10]}), [166; 3]),
        ] {
            let mut pixel = [[0; 4]];
            (lamp.prepare)(&settings, (1, 1))
                .unwrap()
                .paint(0, &mut pixel);
            assert_eq!(pixel[0][..3], rgb);
        }
    }

    fn paint(settings: Value, size: (u32, u32)) -> Vec<[u8; 4]> {
        let solid = prepare(&settings, size).unwrap();
        assert!(!solid.animated());
        let mut pixels = vec![[255; 4]; (size.0 * size.1) as usize];
        solid.paint(0, &mut pixels);
        pixels
    }

    #[test]
    fn legacy_solids_fill_the_layer_without_a_mask() {
        for settings in [
            json!({"color": [12, 34, 56]}),
            json!({"color": [12, 34, 56], "shape": "rectangle"}),
            json!({
                "color": [12, 34, 56],
                "outline": 0,
                "shadow": false,
                "shadow_size": 8,
                "shadow_x": 8
            }),
        ] {
            let solid = prepare(&settings, (16, 64)).unwrap();
            assert!(solid.always_opaque());
            assert_eq!(solid.retained_bytes(), 0);
            assert_eq!(paint(settings, (16, 64)), vec![[12, 34, 56, 255]; 1024]);
        }
        assert!(prepare(&json!({"shape": "circle"}), (0, 1)).is_err());
        assert!(prepare(&json!({"outline_only": true}), (u32::MAX, 16)).is_err());
    }

    #[test]
    fn styled_rectangle_reserves_exact_padding_and_composites_from_shadow_to_fill() {
        let settings = json!({
            "color": [255, 0, 0],
            "outline": 1,
            "outline_color": [0, 255, 0],
            "shadow": true,
            "shadow_color": [0, 0, 255],
            "shadow_size": 1,
            "shadow_x": -2,
            "shadow_y": 2
        });
        let pixels = paint(settings.clone(), (10, 9));
        for (i, pixel) in pixels.iter().enumerate() {
            let (x, y) = (i % 10, i / 10);
            let expected = if (4..9).contains(&x) && (1..5).contains(&y) {
                [255, 0, 0, 255]
            } else if x >= 3 && y < 6 {
                [0, 255, 0, 255]
            } else if x < 9 && y > 0 {
                [0, 0, 255, 255]
            } else {
                [0; 4]
            };
            assert_eq!(*pixel, expected, "{x},{y}");
        }
        let source = prepare(&settings, (10, 9)).unwrap();
        assert!(!source.always_opaque());
        assert_eq!(source.retained_bytes(), 10 * 9 * 4);
    }

    #[test]
    fn all_shapes_keep_their_masks_and_hollow_strokes_inside_the_effects() {
        let Control::Choice(shapes) = descriptor().fields[0].kind else {
            unreachable!()
        };
        for &(shape, _) in shapes {
            for hollow in [false, true] {
                let plain = json!({
                    "shape": shape,
                    "outline_only": hollow,
                    "stroke": 2,
                    "color": [255, 0, 0]
                });
                let base = paint(plain.clone(), (19, 15));
                let mut settings = plain;
                settings["outline"] = 1.into();
                settings["outline_color"] = json!([0, 255, 0]);
                settings["shadow"] = true.into();
                settings["shadow_color"] = json!([0, 0, 255]);
                settings["shadow_x"] = 2.into();
                settings["shadow_y"] = (-1).into();
                let frame = paint(settings.clone(), (23, 18));
                for (i, pixel) in frame.iter().enumerate() {
                    let (x, y) = (i % 23, i / 23);
                    let foreground = (1..20).contains(&x)
                        && (2..17).contains(&y)
                        && base[(y - 2) * 19 + x - 1][3] != 0;
                    assert_eq!(pixel[0] != 0, foreground, "{shape} {hollow} {x} {y}");
                }
                assert!(frame.contains(&[0, 255, 0, 255]), "{shape}");
                assert!(frame.contains(&[0, 0, 255, 255]), "{shape}");
                settings["outline"] = json!(999);
                settings["shadow_size"] = json!(999);
                settings["shadow_y"] = json!(-999);
                for size in [(1, 1), (1, 16), (64, 1), (2, 2), (4, 5)] {
                    assert!(
                        paint(settings.clone(), size).contains(&[255, 0, 0, 255]),
                        "{shape} {size:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn circle_stays_round_on_a_wide_layer_and_ellipse_fills_both_axes() {
        let circle = paint(json!({"shape": "circle"}), (64, 16));
        let ellipse = paint(json!({"shape": "ellipse"}), (64, 16));
        for y in 0..16 {
            for x in 0..64 {
                let i = y * 64 + x;
                if !(24..40).contains(&x) {
                    assert_eq!(circle[i], [0; 4]);
                } else {
                    assert_eq!(circle[i], circle[(x - 24) * 64 + 24 + y]);
                }
            }
        }
        assert_eq!(circle[8 * 64 + 24][3], 255);
        assert_eq!(ellipse[8 * 64][3], 255);
        assert_eq!(ellipse[32][3], 255);
        assert_eq!(ellipse[0][3], 0);
    }

    #[test]
    fn each_shape_has_a_symmetric_outline_inside_its_fill() {
        for shape in [
            "rectangle",
            "rounded",
            "circle",
            "ellipse",
            "triangle",
            "diamond",
            "heart",
            "star",
            "pentagon",
            "hexagon",
            "octagon",
            "plus",
            "cross",
            "arrow",
            "chevron",
        ] {
            for (w, h) in [(16, 16), (15, 21), (32, 32)] {
                let fill = paint(json!({"shape": shape}), (w, h));
                let outline = paint(json!({"shape": shape, "outline_only": true}), (w, h));
                assert!(outline.iter().any(|pixel| pixel[3] > 0), "{shape}");
                assert_ne!(outline, fill, "{shape}");
                for (i, p) in fill.iter().enumerate() {
                    let width = w as usize;
                    let mirror = (i / width + 1) * width - 1 - i % width;
                    assert_eq!(*p, fill[mirror], "{shape}");
                    assert_eq!(outline[i], outline[mirror], "{shape}");
                    assert!(outline[i][3] <= p[3], "{shape}");
                }
            }
        }
    }

    #[test]
    fn new_shapes_have_distinct_masks_at_panel_scale() {
        let mut masks = std::collections::HashSet::new();
        let all = descriptor();
        let Control::Choice(shapes) = all.fields[0].kind else {
            unreachable!()
        };
        for &(shape, _) in shapes {
            if shape == "ellipse" {
                continue;
            }
            let mask = paint(json!({"shape": shape}), (16, 16));
            assert!(masks.insert(mask), "{shape}");
        }
    }

    #[test]
    fn outlined_layer_reveals_the_scene_underneath() {
        let mut registry = Registry::default();
        registry.add(descriptor()).unwrap();
        let backdrop = Layer::new("solid", json!({"color": [0, 0, 100]}));
        let outline = Layer::new(
            "solid",
            json!({
                "color": [255, 0, 0],
                "outline_only": true,
                "stroke": 2
            }),
        );
        let scene = Scene {
            name: "Two layers".into(),
            layers: vec![backdrop, outline],
        };
        let prepared = scene.prepare(&registry, (7, 7)).unwrap();
        let mut canvas = Canvas::default();
        prepared.render(0, &mut canvas);
        for (i, &pixel) in canvas.rgb.iter().enumerate() {
            let inner = (2..=4).contains(&(i % 7)) && (2..=4).contains(&(i / 7));
            assert_eq!(pixel, if inner { [0, 0, 100] } else { [255, 0, 0] });
        }
    }
}
