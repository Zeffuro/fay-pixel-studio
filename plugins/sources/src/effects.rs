use crate::text::Strip;
use pixel_core::Source;
use std::f64::consts::{PI, TAU};

mod clock;
pub(crate) use clock::ClockFont;
mod settings;
pub(crate) use clock::time_text;
pub(crate) use settings::register;

type Rgb = [u8; 3];
type Pixel = [u8; 4];

struct Matrix {
    rgb: Rgb,
    glow: Rgb,
    speed: u64,
    trail: u32,
    spacing: usize,
    offset: i32,
    up: bool,
}

enum Pattern {
    Pulse {
        rgb: Rgb,
        thickness: u64,
    },
    Rainbow {
        palette: Vec<Pixel>,
        vertical: bool,
        reverse: bool,
    },
    Fire {
        rgb: Rgb,
        heat: f64,
        height: f64,
        density: f64,
    },
    Heart {
        rgb: Rgb,
        beat: f64,
    },
    Matrix(Matrix),
    Alarm {
        colors: [Rgb; 2],
        interval: u64,
    },
    Goal(Strip, Rgb),
}

struct Effect {
    size: (u32, u32),
    pattern: Pattern,
    freeze_ms: Option<u64>,
    transparent: bool,
}

fn opaque([r, g, b]: Rgb) -> Pixel {
    [r, g, b, 255]
}

fn rainbow(x: u32, width: u32) -> Pixel {
    let hue = f64::from(x) * 6.0 / f64::from(width);
    let up = (hue.fract() * 255.0).round_ties_even() as u8;
    let down = ((1.0 - hue.fract()) * 255.0).round_ties_even() as u8;
    opaque(match hue as u32 {
        0 => [255, up, 0],
        1 => [down, 255, 0],
        2 => [0, 255, up],
        3 => [0, down, 255],
        4 => [up, 0, 255],
        _ => [255, 0, down],
    })
}

fn heart(pixels: &mut [Pixel], (w, h): (u32, u32), scale: f64, rgb: Rgb) {
    let points: [(f64, f64); 80] = std::array::from_fn(|i| {
        let a = i as f64 * TAU / 80.0;
        (
            f64::from(w) / 2.0 + scale * 16.0 * a.sin().powi(3),
            f64::from(h) / 2.0
                - scale
                    * (13.0 * a.cos()
                        - 5.0 * (2.0 * a).cos()
                        - 2.0 * (3.0 * a).cos()
                        - (4.0 * a).cos()),
        )
    });
    for (y, row) in pixels.chunks_exact_mut(w as usize).enumerate() {
        let y = y as f64 + 0.5;
        let mut crossings = [0usize; 80];
        let mut count = 0;
        let mut prev = points[79];
        for &(x1, y1) in &points {
            let (x0, y0) = prev;
            if (y0 > y) != (y1 > y) {
                let x = x0 + (y - y0) * (x1 - x0) / (y1 - y0);
                crossings[count] = (x.round() as usize).min(row.len());
                count += 1;
            }
            prev = (x1, y1);
        }
        crossings[..count].sort_unstable();
        for pair in crossings[..count].as_chunks::<2>().0 {
            row[pair[0]..pair[1]].fill(opaque(rgb));
        }
    }
}

impl Effect {
    fn cycle(&self) -> u64 {
        match &self.pattern {
            Pattern::Pulse { .. } => 2000,
            Pattern::Rainbow { palette, .. } => palette.len() as u64 * 50,
            Pattern::Fire { .. } => 6283,
            Pattern::Heart { .. } => 1257,
            Pattern::Matrix(matrix) => (u64::from(self.size.1) * 1000).div_ceil(matrix.speed),
            Pattern::Alarm { interval, .. } => 2 * interval,
            Pattern::Goal(..) => 1600,
        }
    }

    fn background(&self) -> Pixel {
        if self.transparent {
            [0; 4]
        } else {
            opaque([0; 3])
        }
    }
}

impl Source for Effect {
    fn always_opaque(&self) -> bool {
        !self.transparent
            && matches!(
                self.pattern,
                Pattern::Matrix(_)
                    | Pattern::Heart { .. }
                    | Pattern::Pulse { .. }
                    | Pattern::Fire { .. }
                    | Pattern::Alarm { .. }
                    | Pattern::Rainbow { .. }
            )
    }

    fn animated(&self) -> bool {
        self.freeze_ms.is_none()
    }

    fn duration_ms(&self) -> Option<u64> {
        self.animated().then(|| self.cycle())
    }

    fn paint(&self, ms: u64, pixels: &mut [Pixel]) {
        let (w, h) = self.size;
        let ms = self.freeze_ms.unwrap_or(ms);
        let ms = ms % self.cycle();
        let t = ms as f64 / 1000.0;
        match &self.pattern {
            Pattern::Alarm { colors, interval } => {
                let phase = (ms / interval) as usize;
                pixels.fill(if self.transparent && phase == 1 {
                    [0; 4]
                } else {
                    opaque(colors[phase])
                });
            }
            Pattern::Rainbow {
                palette,
                vertical,
                reverse,
            } => {
                let mut offset = (ms / 50) as usize;
                if *reverse {
                    offset = palette.len() - offset;
                }
                for (y, output) in pixels.chunks_exact_mut(w as usize).enumerate() {
                    if *vertical {
                        output.fill(palette[(y + offset) % palette.len()]);
                    } else {
                        let (a, b) = output.split_at_mut(palette.len() - offset);
                        a.copy_from_slice(&palette[offset..]);
                        b.copy_from_slice(&palette[..offset]);
                    }
                }
            }
            Pattern::Heart { rgb, beat } => {
                let scale = f64::from(w.min(h)) * (0.027 + 0.004 * beat * (5.0 * t).sin());
                pixels.fill(self.background());
                heart(pixels, self.size, scale, *rgb);
            }
            Pattern::Goal(text, rgb) => {
                let center = ((f64::from(w) + 16.0) * t / 1.6).round() - 8.0;
                let glow = (80.0 + 52.5 * (1.0 + (t * TAU / 1.6).sin())).round() as u8;
                for (y, row) in pixels.chunks_exact_mut(w as usize).enumerate() {
                    let band = center - 5.0 + 10.0 * y as f64 / f64::from((h - 1).max(1));
                    for (x, pixel) in row.iter_mut().enumerate() {
                        *pixel = opaque(if (x as f64 - band).abs() <= 3.0 {
                            [glow, 80, 8]
                        } else if y == 0 || y + 1 == h as usize || x == 0 || x + 1 == w as usize {
                            [glow, glow / 4, 0]
                        } else {
                            [0; 3]
                        });
                    }
                }
                text.center(pixels, w, (0, 0, w, h), *rgb);
            }
            Pattern::Pulse { rgb, thickness } => {
                let length = f64::from(w.min(h));
                let radius = length * (0.27 + 0.09 * (t * PI).sin());
                let edge = if *thickness == 0 {
                    (length * 0.1).max(1.5)
                } else {
                    *thickness as f64
                };
                for (y, row) in pixels.chunks_exact_mut(w as usize).enumerate() {
                    for (x, pixel) in row.iter_mut().enumerate() {
                        let r = (x as f64 - f64::from(w - 1) / 2.0)
                            .hypot(y as f64 - f64::from(h - 1) / 2.0);
                        let v = (1.0 - (r - radius).abs() / edge).max(0.0).powi(2);
                        *pixel = if self.transparent {
                            [rgb[0], rgb[1], rgb[2], (255.0 * v) as u8]
                        } else {
                            opaque(rgb.map(|c| (f64::from(c) * v) as u8))
                        };
                    }
                }
            }
            Pattern::Fire {
                rgb,
                heat,
                height,
                density,
            } => {
                let base = f64::from(h - 1);
                for (y, row) in pixels.chunks_exact_mut(w as usize).enumerate() {
                    let y = base - (base - y as f64) / height;
                    for (x, pixel) in row.iter_mut().enumerate() {
                        let x = x as f64;
                        let v = (y / f64::from(h) * 1.25
                            + 0.17 * (x * 0.65 + t * 5.0).sin()
                            + 0.12 * (y * 0.7 - x * 0.4 + t * 8.0).sin()
                            - 0.25
                            + (heat - 1.0))
                            .clamp(0.0, 1.0);
                        *pixel = if self.transparent {
                            // Only feather the flame tips. The core must cover bright lower layers.
                            let coverage = (v / 0.15 * density).min(1.0).min(*density);
                            [
                                rgb[0],
                                (f64::from(rgb[1]) * v.powi(2)) as u8,
                                (f64::from(rgb[2]) * v.powi(6)) as u8,
                                (255.0 * coverage) as u8,
                            ]
                        } else {
                            opaque([
                                (f64::from(rgb[0]) * v) as u8,
                                (f64::from(rgb[1]) * v.powi(3)) as u8,
                                (f64::from(rgb[2]) * v.powi(7)) as u8,
                            ])
                        };
                    }
                }
            }
            Pattern::Matrix(matrix) => {
                let phase = (ms * matrix.speed / 1000) as i32;
                for (y, row) in pixels.chunks_exact_mut(w as usize).enumerate() {
                    for (x, pixel) in row.iter_mut().enumerate() {
                        let y = if matrix.up {
                            h as i32 - 1 - y as i32
                        } else {
                            y as i32
                        };
                        let v = (y - phase - x as i32 * matrix.offset).rem_euclid(h as i32) as u32;
                        if !x.is_multiple_of(matrix.spacing) || v >= matrix.trail {
                            *pixel = self.background();
                            continue;
                        }
                        let brightness = 255 - v * 225 / (matrix.trail - 1).max(1);
                        *pixel = opaque(std::array::from_fn(|i| {
                            let channel = (u32::from(matrix.rgb[i]) * brightness / 255) as u8;
                            channel.saturating_add(if v < 2 { matrix.glow[i] } else { 0 })
                        }));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_core::Registry;
    use serde_json::json;

    fn source(id: &str) -> Box<dyn Source> {
        let mut registry = Registry::default();
        register(&mut registry).unwrap();
        let info = registry.get(id).unwrap();
        (info.prepare)(&info.defaults, (64, 16)).unwrap()
    }

    #[test]
    fn frozen_effects_match_the_selected_time_and_have_no_playback_clock() {
        let mut registry = Registry::default();
        register(&mut registry).unwrap();
        for id in [
            "rainbow", "pulse", "heart", "alarm", "matrix", "goal", "fire",
        ] {
            let live = registry.prepare(id, &json!({}), (64, 16)).unwrap();
            let cycle = live.duration_ms().unwrap();
            let mut settings = registry.get(id).unwrap().defaults.clone();
            let time = cycle + cycle * 3 / 4;
            settings["freeze"] = true.into();
            settings["freeze_ms"] = time.into();
            let frozen = registry.prepare(id, &settings, (64, 16)).unwrap();
            assert!(!frozen.animated() && !frozen.requires_live_input(), "{id}");
            assert_eq!(frozen.duration_ms(), None, "{id}");
            let mut expected = vec![[0; 4]; 1024];
            let mut actual = expected.clone();
            live.paint(time, &mut expected);
            for ms in [0, time, u64::MAX] {
                frozen.paint(ms, &mut actual);
                assert_eq!(actual, expected, "{id} at {ms} ms");
            }
        }
        let clock = registry
            .prepare("clock", &json!({"freeze": true}), (64, 16))
            .unwrap();
        assert!(clock.animated() && clock.requires_live_input());
    }

    #[test]
    fn matrix_preserves_legacy_colors_and_column_timing() {
        let matrix = source("matrix");
        let mut pixels = vec![[0; 4]; 1024];
        assert_eq!(matrix.duration_ms(), Some(1778));
        for ms in [0, 111, 112, 1777, 1778] {
            matrix.paint(ms, &mut pixels);
            for (i, &pixel) in pixels.iter().enumerate() {
                let phase = ((ms % 1778) * 9 / 1000) as i32;
                let v = (i as i32 / 64 - phase - (i as i32 % 64) * 17).rem_euclid(16);
                assert_eq!(
                    pixel,
                    [
                        0,
                        (255 - v * 45).max(0) as u8,
                        if v < 2 { 25 } else { 0 },
                        255
                    ]
                );
            }
        }
    }

    #[test]
    fn matrix_controls_change_motion_and_leave_the_background_visible() {
        let mut registry = Registry::default();
        register(&mut registry).unwrap();
        let settings = json!({
            "speed": 5,
            "trail": 1,
            "spacing": 2,
            "offset": -1,
            "direction": "up",
            "color": [240, 0, 10],
            "glow": [50, 90, 0],
            "transparent": true
        });
        let matrix = registry.prepare("matrix", &settings, (4, 8)).unwrap();
        assert_eq!(matrix.duration_ms(), Some(1600));
        let mut pixels = [[0; 4]; 32];
        matrix.paint(200, &mut pixels);
        assert_eq!(pixels[6 * 4], [255, 90, 10, 255]);
        assert_eq!(pixels[2], [255, 90, 10, 255]);
        assert_eq!(pixels.iter().filter(|p| p[3] > 0).count(), 2);
        let invalid = json!({"speed": 0, "trail": 0, "spacing": 0, "offset": i64::MIN});
        let bounded = registry.prepare("matrix", &invalid, (4, 8)).unwrap();
        assert_eq!(bounded.duration_ms(), Some(8000));
        bounded.paint(u64::MAX, &mut pixels);
        assert!(pixels.iter().all(|p| p[3] == 255));
    }

    #[test]
    fn vertical_rainbow_tracks_height_and_reverse_wrap() {
        let mut registry = Registry::default();
        register(&mut registry).unwrap();
        let settings = json!({"direction": "down", "bands": 2});
        let vertical = registry.prepare("rainbow", &settings, (4, 16)).unwrap();
        assert_eq!(vertical.duration_ms(), Some(800));
        let mut pixels = [[0; 4]; 64];
        vertical.paint(50, &mut pixels);
        for (i, row) in pixels.as_chunks::<4>().0.iter().enumerate() {
            assert!(row.iter().all(|p| *p == rainbow((i as u32 + 7) % 8, 8)));
        }
    }

    #[test]
    fn transparent_fire_covers_white_clock_digits_but_leaves_the_top_clear() {
        use pixel_core::{Canvas, Layer, Scene};
        let mut registry = Registry::default();
        register(&mut registry).unwrap();
        let clock = Layer::new(
            "clock",
            json!({
                "color": [255, 255, 255],
                "blink": false,
                "transparent": true
            }),
        );
        let fire = Layer::new("fire", json!({"heat": 55, "transparent": true}));
        let mut scene = Scene {
            name: String::new(),
            layers: vec![clock, fire],
        };
        let composite = scene.prepare(&registry, (64, 16)).unwrap();
        scene.layers.pop();
        let digits = scene.prepare(&registry, (64, 16)).unwrap();
        let mut before = Canvas::default();
        let mut after = Canvas::default();
        digits.render(0, &mut before);
        let lower_digits: Vec<_> = (12 * 64..16 * 64)
            .filter(|&i| before.rgb[i] == [255; 3])
            .collect();
        assert!(lower_digits.len() >= 40);
        for ms in (0..6283).step_by(100) {
            composite.render(ms, &mut after);
            assert!(after.rgb[..5 * 64].contains(&[255; 3]));
            assert!(after.rgb[..5 * 64].contains(&[0; 3]));
            let covered = lower_digits
                .iter()
                .filter(|&&i| after.rgb[i][0] == 255 && after.rgb[i][2] < 16)
                .count();
            assert!(
                covered * 2 >= lower_digits.len(),
                "only {covered} covered at {ms} ms"
            );
        }
    }

    #[test]
    fn transparent_fire_reaches_over_bright_layers_without_raising_the_base_heat() {
        let mut registry = Registry::default();
        register(&mut registry).unwrap();
        let render = |height, density| {
            let fire = registry
                .prepare(
                    "fire",
                    &json!({
                        "heat": 45, "transparent": true, "flame_height": height, "density": density
                    }),
                    (64, 16),
                )
                .unwrap();
            let mut pixels = [[0; 4]; 1024];
            fire.paint(600, &mut pixels);
            pixels
        };
        let original = render(100, 100);
        let taller = render(175, 100);
        let dense = render(175, 200);
        assert!(render(100, 0).iter().all(|p| p[3] == 0));
        assert_eq!(render(100, 50).iter().map(|p| p[3]).max(), Some(127));
        assert_eq!(original[960..], taller[960..]);
        let alpha = |p: &[[u8; 4]]| p.iter().map(|p| u32::from(p[3])).sum::<u32>();
        let lower_digits = 10 * 64..13 * 64;
        assert!(alpha(&taller[lower_digits.clone()]) > alpha(&original[lower_digits.clone()]));
        assert!(alpha(&dense[lower_digits.clone()]) > alpha(&taller[lower_digits]));
        for (a, b) in dense.iter().zip(taller) {
            assert_eq!(a[..3], b[..3]);
            assert!(a[3] >= b[3]);
        }
    }

    #[test]
    fn transparent_backgrounds_expose_the_corners_without_erasing_the_effect() {
        let mut registry = Registry::default();
        register(&mut registry).unwrap();
        for id in ["heart", "pulse", "fire"] {
            let effect = registry
                .prepare(id, &json!({"transparent": true}), (16, 16))
                .unwrap();
            let mut pixels = [[255; 4]; 256];
            effect.paint(0, &mut pixels);
            assert_eq!(pixels[0][3], 0, "{id}");
            assert!(pixels.iter().any(|p| p[3] > 0), "{id}");
        }
    }

    #[test]
    fn rainbow_advances_exactly_one_column_through_wrap() {
        let rainbow = source("rainbow");
        let mut first = vec![[0; 4]; 1024];
        let mut next = first.clone();
        rainbow.paint(0, &mut first);
        assert_eq!(first[0], [255, 0, 0, 255]);
        for step in 1..=64 {
            rainbow.paint(step * 50, &mut next);
            first.rotate_left(1);
            assert_eq!(first, next);
        }
        assert_eq!(next[0], [255, 0, 0, 255]);
    }

    #[test]
    fn pulse_frames_are_opaque_and_never_blank() {
        let pulse = source("pulse");
        for step in 0..40 {
            let mut pixels = vec![[0; 4]; 1024];
            pulse.paint(step * 50, &mut pixels);
            assert!(pixels.iter().all(|p| p[3] == 255));
            assert!(pixels.iter().any(|p| p[0] > 0));
        }
    }

    #[test]
    fn alarm_uses_both_chosen_colors_and_interval_on_repeat() {
        let mut registry = Registry::default();
        register(&mut registry).unwrap();
        let settings = json!({
            "color": [12, 34, 56],
            "secondary": [78, 90, 12],
            "interval": 125
        });
        let alarm = registry.prepare("alarm", &settings, (2, 1)).unwrap();
        assert_eq!(alarm.duration_ms(), Some(250));
        let mut pixels = [[0; 4]; 2];
        for (ms, rgb) in [
            (124, [12, 34, 56]),
            (125, [78, 90, 12]),
            (250, [12, 34, 56]),
        ] {
            alarm.paint(ms, &mut pixels);
            assert_eq!(pixels, [opaque(rgb); 2]);
        }
    }

    #[test]
    fn alarm_alternates_at_exact_half_seconds() {
        let alarm = source("alarm");
        let mut pixels = vec![[0; 4]; 1024];
        for (ms, rgb) in [
            (499, [166, 0, 9]),
            (500, [12, 38, 172]),
            (999, [12, 38, 172]),
            (1000, [166, 0, 9]),
        ] {
            alarm.paint(ms, &mut pixels);
            assert!(pixels.iter().all(|p| *p == opaque(rgb)));
        }
    }

    #[test]
    fn clock_background_can_reveal_lower_layers_while_digits_stay_live() {
        let mut registry = Registry::default();
        register(&mut registry).unwrap();
        for value in [json!({}), json!({"transparent": true})] {
            let clock = registry.prepare("clock", &value, (19, 7)).unwrap();
            let mut pixels = [[7; 4]; 133];
            clock.paint(0, &mut pixels);
            assert!(clock.requires_live_input() && clock.animated());
            assert!(pixels.contains(&[211, 255, 242, 255]));
            assert!(pixels.contains(&if value["transparent"] == true {
                [0; 4]
            } else {
                [0, 0, 0, 255]
            }));
        }
    }

    #[test]
    fn clock_blinks_only_the_center_separator() {
        for size in [(64, 16), (16, 64)] {
            let mut on = vec![[0; 4]; 1024];
            let mut off = on.clone();
            let clock = clock::Clock::new(&json!({"color": [255, 255, 255]}), size);
            clock.paint_time(&mut on, 20, 41, 0);
            clock.paint_time(&mut off, 20, 41, 1);
            assert_ne!(on, off);
            assert!(off.contains(&[255; 4]));
            for (i, (a, b)) in on.iter().zip(off.iter()).enumerate() {
                if a != b {
                    let (x, y) = (i as u32 % size.0, i as u32 / size.0);
                    if size.0 == 64 {
                        assert!((30..33).contains(&x) && matches!(y, 3..=5 | 9..=11));
                    } else {
                        assert_eq!(x, 7);
                        assert!(matches!(y, 31 | 33));
                    }
                }
            }
        }
    }
}
