use crate::{color, field};
use pixel_core::{Control, Descriptor, Source};
use serde_json::{Value, json};
use std::f64::consts::TAU;

#[cfg(test)]
mod tests;

type Rgb = [u8; 3];
type Point = (f64, f64);

const WHITE: Rgb = [255; 3];
const GOLD: Rgb = [255, 190, 48];
const FESTIVE: [Rgb; 7] = [
    [255, 41, 98],
    [40, 211, 255],
    GOLD,
    [198, 93, 255],
    [31, 255, 155],
    [255, 92, 40],
    [255, 67, 207],
];

pub(super) fn descriptor() -> Descriptor {
    Descriptor {
        id: "particles",
        title: "sources-particles",
        defaults: json!({
            "style": "fireworks", "density": 100, "speed": 100, "gravity": 100,
            "trail": 100, "seed": 42, "color": WHITE, "freeze": false, "freeze_ms": 0
        }),
        fields: vec![
            field(
                "style",
                "sources-panel-style",
                Control::Choice(&[
                    ("fireworks", "sources-particles-fireworks"),
                    ("confetti", "sources-particles-confetti"),
                    ("snow", "sources-panel-snow"),
                    ("sparks", "sources-particles-sparks"),
                    ("stars", "sources-particles-stars"),
                ]),
            ),
            field(
                "density",
                "sources-particles-density",
                Control::Number(10, 300),
            ),
            field("speed", "sources-particles-speed", Control::Number(25, 300)),
            field(
                "gravity",
                "sources-particles-gravity",
                Control::Number(0, 200),
            ),
            field("trail", "sources-particles-trail", Control::Number(0, 200)),
            field("seed", "sources-particles-seed", Control::Number(0, 9999)),
            field("color", "sources-particles-tint", Control::Color),
            field("freeze", "sources-freeze", Control::Toggle),
            field(
                "freeze_ms",
                "sources-freeze-ms",
                Control::Number(0, 4_096_000),
            ),
        ],
        prepare,
    }
}

#[derive(Clone, Copy)]
enum Style {
    Fireworks,
    Confetti,
    Snow,
    Sparks,
    Stars,
}

struct Particles {
    style: Style,
    size: (u32, u32),
    cycle_ms: u64,
    freeze_ms: Option<u64>,
    seed: u32,
    count: u32,
    gravity: f64,
    trail: f64,
    tint: Rgb,
}

fn prepare(settings: &Value, size: (u32, u32)) -> anyhow::Result<Box<dyn Source>> {
    pixel_core::validate_size(size)?;
    let number = |key: &str, default, min, max| {
        settings[key].as_i64().unwrap_or(default).clamp(min, max) as u64
    };
    let (style, events) = match settings["style"].as_str() {
        Some("confetti") => (Style::Confetti, 84.0),
        Some("snow") => (Style::Snow, 60.0),
        Some("sparks") => (Style::Sparks, 144.0),
        Some("stars") => (Style::Stars, 27.0),
        _ => (Style::Fireworks, if size.0 > size.1 { 12.0 } else { 9.0 }),
    };
    let scale = (f64::from(size.0 * size.1) / 1024.0).sqrt().clamp(0.5, 6.0);
    let density = number("density", 100, 10, 300) as f64 / 100.0;
    let speed = number("speed", 100, 25, 300);
    Ok(Box::new(Particles {
        style,
        size,
        cycle_ms: (600_000 + speed / 2) / speed,
        freeze_ms: (settings["freeze"] == true).then(|| number("freeze_ms", 0, 0, 4_096_000)),
        seed: number("seed", 42, 0, 9999) as u32,
        count: (events * scale * density).round().max(1.0) as u32,
        gravity: number("gravity", 100, 0, 200) as f64 / 100.0,
        trail: number("trail", 100, 0, 200) as f64 / 100.0,
        tint: color(&settings["color"], WHITE),
    }))
}

struct Random(u32);

impl Random {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(self.0) / 4_294_967_296.0
    }
}

struct Frame<'a> {
    width: f64,
    height: f64,
    unit: f64,
    pixels: &'a mut [[u8; 4]],
    tint: Rgb,
}

impl Frame<'_> {
    fn point(&mut self, (x, y): Point, rgb: Rgb, alpha: f64) {
        let left = x.floor() as i32;
        let top = y.floor() as i32;
        for row in top..=top + 1 {
            if !(0..self.height as i32).contains(&row) {
                continue;
            }
            for col in left..=left + 1 {
                if !(0..self.width as i32).contains(&col) {
                    continue;
                }
                let weight =
                    (1.0 - (x - f64::from(col)).abs()) * (1.0 - (y - f64::from(row)).abs());
                let a = (255.0 * alpha * (weight * 1.55).min(1.0)).round() as u8;
                let dst = &mut self.pixels[row as usize * self.width as usize + col as usize];
                // Keep the brightest sample where a trail overlaps its own tip.
                if a > dst[3] {
                    for i in 0..3 {
                        dst[i] = (u16::from(rgb[i]) * u16::from(self.tint[i]) / 255) as u8;
                    }
                    dst[3] = a;
                }
            }
        }
    }

    fn streak(&mut self, path: impl Fn(f64) -> Point, age: f64, trail: f64, rgb: Rgb, alpha: f64) {
        let end = path(age);
        let start = path((age - trail).max(0.0));
        let steps = ((end.0 - start.0).hypot(end.1 - start.1) * 1.5)
            .ceil()
            .min(64.0) as u32;
        for i in 1..=steps {
            let t = f64::from(i) / f64::from(steps + 1);
            self.point(path(age - age.min(trail) * t), rgb, alpha * (1.0 - t));
        }
        self.point(end, rgb, alpha);
    }

    fn flash(&mut self, (x, y): Point, rgb: Rgb, strength: f64) {
        self.point((x, y), WHITE, strength);
        for d in [-1.0, 1.0] {
            self.point((x + d, y), rgb, strength * 0.55);
            self.point((x, y + d), rgb, strength * 0.55);
        }
    }
}

impl Source for Particles {
    fn animated(&self) -> bool {
        self.freeze_ms.is_none()
    }

    fn duration_ms(&self) -> Option<u64> {
        self.animated().then_some(self.cycle_ms)
    }

    fn loop_duration_ms(&self) -> Option<u64> {
        self.duration_ms()
    }

    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        pixels.fill([0; 4]);
        let (w, h) = self.size;
        if pixels.len() != (w * h) as usize {
            return;
        }
        let mut frame = Frame {
            width: f64::from(w),
            height: f64::from(h),
            unit: f64::from(w.min(h)),
            pixels,
            tint: self.tint,
        };
        let time =
            (self.freeze_ms.unwrap_or(ms) % self.cycle_ms) as f64 * 6.0 / self.cycle_ms as f64;
        for i in 0..self.count {
            // Derive each launch independently so arbitrary seeks replay the same trails.
            let key = (self.seed * 4096 + i).wrapping_mul(0x9e37_79b9);
            let mut rng = Random(key ^ (key >> 16));
            let interval = 6.0 / f64::from(self.count);
            let offset = f64::from(i) * interval + rng.next() * 0.22 * interval.min(0.5);
            let age = (time + 1.12 - offset).rem_euclid(6.0);
            match self.style {
                Style::Fireworks => self.firework(&mut frame, i, age, rng),
                Style::Sparks => self.spark(&mut frame, age, rng),
                Style::Stars => self.star(&mut frame, age, rng),
                Style::Snow | Style::Confetti => self.fall(&mut frame, i, age, rng),
            }
        }
    }
}

impl Particles {
    fn firework(&self, f: &mut Frame, i: u32, age: f64, mut rng: Random) {
        let rise = 0.54 + 0.18 * rng.next();
        let t = age - rise;
        if t > 1.65 {
            return;
        }
        let count = f64::from(self.count);
        let stride = (0.382 * count).round();
        let band = (stride * f64::from(i) / count + 0.44 + 0.1 * rng.next()).fract();
        let spread = if f.width > f.height { 0.82 } else { 0.58 };
        let x = (f.width - 1.0) * (0.5 + spread * (band - 0.5));
        let y = (f.height - 1.0) * (0.22 + 0.26 * rng.next());
        let drift = (rng.next() - 0.5) * f.unit * 0.35;
        let shell = FESTIVE[(i + self.seed) as usize % FESTIVE.len()];
        if t < 0.0 {
            let bottom = f.height;
            let path = |s: f64| {
                let left = 1.0 - s / rise;
                (x + left * drift, y + (bottom - y) * left.powf(1.6))
            };
            f.streak(path, age, 0.31 * self.trail, GOLD, 0.93);
            f.point(path(age), WHITE, 1.0);
            return;
        }

        if t < 0.22 {
            f.flash((x, y), GOLD, 1.0 - t / 0.22);
        }
        let radius = f.unit * (0.41 + 0.18 * rng.next());
        let angle = TAU * rng.next();
        let rays = (f.unit * 0.84).round().clamp(10.0, 54.0) as u32;
        for ray in 0..rays {
            let a = angle + TAU * (f64::from(ray) + rng.next() * 0.36) / f64::from(rays);
            let (dy, dx) = a.sin_cos();
            let inner = ray % 3 == 1;
            let reach = radius * (0.84 + 0.24 * rng.next()) * if inner { 0.62 } else { 1.0 };
            let life = 1.06 + 0.59 * rng.next();
            let phase = rng.next() * TAU;
            if t >= life {
                continue;
            }
            let path = |s: f64| {
                let r = reach * (1.0 - (-2.45 * s).exp());
                (
                    x + dx * r,
                    y + dy * r + self.gravity * radius * 0.48 * s * s,
                )
            };
            let twinkle = 0.81 + 0.19 * (phase + t * 26.0).cos();
            let fade = ((life - t) * 1.6).min(1.0);
            let alpha = fade * if t < 0.5 { 1.0 } else { twinkle };
            let rgb = if inner { GOLD } else { shell };
            f.streak(path, t, 0.27 * self.trail, rgb, alpha);
            if t < 0.08 || (t > 0.72 && twinkle > 0.96) {
                f.point(path(t), WHITE, (alpha * 1.15).min(1.0));
            }
        }
    }

    fn spark(&self, f: &mut Frame, age: f64, mut rng: Random) {
        let life = 0.8 + rng.next() * 0.82;
        if age >= life {
            return;
        }
        let x = rng.next() * (f.width - 1.0);
        let dx = (rng.next() - 0.5) * f.unit * 0.92;
        let bottom = f.height;
        let height = (0.28 + rng.next() * 0.62) * bottom;
        let path = |s: f64| {
            (
                x + dx * s,
                bottom - height * (3.5 * s - 3.0 * self.gravity * s * s),
            )
        };
        let t = age / life;
        let rgb = [
            255,
            (235.0 - t * 183.0) as u8,
            (145.0 * (1.0 - t).powi(4)) as u8,
        ];
        f.streak(path, t, 0.13 * self.trail, rgb, ((1.0 - t) * 2.0).min(1.0));
    }

    fn star(&self, f: &mut Frame, age: f64, mut rng: Random) {
        let life = 0.65 + rng.next() * 0.61;
        if age >= life * (1.0 + 0.38 * self.trail) {
            return;
        }
        let travel = f.unit * (0.85 + 0.6 * rng.next());
        let x = (f.width - 1.0) * rng.next() + travel * 0.5;
        let distance = f.height + 2.0;
        let path = |s: f64| {
            (
                x - travel * s,
                distance * s * (1.0 + self.gravity * 0.22 * (s - 1.0)) - 1.0,
            )
        };
        let t = age / life;
        let rgb = if rng.next() < 0.3 {
            GOLD
        } else {
            [84, 155, 255]
        };
        f.streak(path, t, 0.38 * self.trail, rgb, 0.83);
        f.flash(path(t), [181, 244, 255], 1.0);
    }

    fn fall(&self, f: &mut Frame, i: u32, age: f64, mut rng: Random) {
        let snow = matches!(self.style, Style::Snow);
        let life = if snow {
            2.8 + rng.next() * 2.6
        } else {
            1.55 + rng.next() * 1.95
        };
        if age >= life {
            return;
        }
        let t = age / life;
        let phase = TAU * rng.next();
        let x = (f.width - 1.0) * rng.next();
        let drift = f.unit * (0.04 + 0.08 * rng.next());
        let distance = f.height + 2.0;
        let path = |s: f64| {
            let sway = (phase + s * if snow { 6.0 } else { 13.0 }).sin();
            (
                x + drift * sway,
                distance * s * (1.0 + self.gravity * 0.33 * (s - 1.0)) - 1.5,
            )
        };
        if snow {
            let rgb = [178 + (70.0 * rng.next()) as u8, 226, 255];
            let brightness = 0.36 + 0.64 * (5.4 - life) / 2.6;
            f.streak(path, t, 0.03 * self.trail, rgb, brightness);
        } else {
            let rgb = FESTIVE[i as usize % FESTIVE.len()];
            let angle = phase + 21.0 * t;
            let light = 0.48 + 0.52 * angle.cos().abs();
            let (x, y) = path(t);
            f.streak(path, t, 0.04 * self.trail, rgb, light);
            f.point(
                (x + angle.sin(), y + 0.85 * (angle * 0.5).cos()),
                rgb,
                light,
            );
        }
    }
}
