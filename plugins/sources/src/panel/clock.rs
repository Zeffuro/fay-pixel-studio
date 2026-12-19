use chrono::{NaiveDateTime, Timelike};
use std::f32::consts::TAU;

type Color = [u8; 3];
const BLUE: Color = [50, 150, 255];
const ICE: Color = [90, 220, 255];
const GREEN: Color = [25, 255, 90];
const RED: Color = [255, 36, 64];
const SAND: Color = [255, 185, 88];
const WHITE: Color = [235, 250, 255];
const INK: Color = [0, 0, 0];

struct Face([[u8; 4]; 1024]);

impl Face {
    fn dot(&mut self, x: i32, y: i32, [r, g, b]: Color) {
        if (0..64).contains(&x) && (0..16).contains(&y) {
            self.0[(y * 64 + x) as usize] = [r, g, b, 255];
        }
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Color) {
        for j in y..y + h {
            for i in x..x + w {
                self.dot(i, j, c);
            }
        }
    }

    fn digit(&mut self, x: i32, n: u32, h: i32, style: u8, c: Color) {
        let bits = [0x3f, 6, 0x5b, 0x4f, 0x66, 0x6d, 0x7d, 7, 0x7f, 0x6f][n as usize];
        let top = (16 - h) / 2;
        let cut = match style {
            2 | 4 => 1,
            3 => 2,
            _ => 0,
        };
        for (mask, y) in [(1, top), (64, 7), (8, 14 - top)] {
            if bits & mask != 0 {
                self.rect(x + cut, y, 8 - 2 * cut, 2, c);
            }
        }
        for (mask, dx, dy) in [(2, 6, top), (4, 6, 8), (16, 0, 8), (32, 0, top)] {
            if bits & mask != 0 {
                self.rect(x + dx, dy + if dy < 8 { cut } else { 0 }, 2, h / 2 - cut, c);
            }
        }
    }

    fn sprite(&mut self, style: u8, ms: u64, now: NaiveDateTime) {
        let tick = (ms / 180 % 24) as i32;
        match style {
            1 => {
                let flip = tick % 8 < 4;
                for (y, line) in [
                    "   bbbbbbbb   ",
                    "   bbbbbbbb   ",
                    "   bbbbbbbbbbb",
                    "   bbbbbbbbbbb",
                    "   ssbsbs ss  ",
                    "   ssbsbs ss  ",
                    "   sssssssss  ",
                    "   ssrrrrrss  ",
                    "  ggggggggggg ",
                    "   bbbbbbb    ",
                    "   bbbbbbb    ",
                    "   bbbbbbb    ",
                    "   bbb bbb    ",
                    "   bbb bbb    ",
                    "   rr   rr    ",
                    "   rr   rr    ",
                ]
                .iter()
                .enumerate()
                {
                    for (x, p) in line.bytes().enumerate() {
                        let c = match p {
                            b'b' => BLUE,
                            b'g' => GREEN,
                            b'r' => RED,
                            b's' => [255, 160, 103],
                            _ => continue,
                        };
                        self.dot(if flip { x as i32 + 4 } else { 17 - x as i32 }, y as i32, c);
                    }
                }
                for x in [4, 16] {
                    self.rect(x, if tick % 2 == 0 { 7 } else { 9 }, 2, 2, SAND);
                }
            }
            2 => {
                for y in 0..16 {
                    let r = (2 * y - 15i32).abs().div_euclid(2).min(5);
                    let edge = if y == 0 || y == 15 { SAND } else { BLUE };
                    self.dot(9 - r, y, edge);
                    self.dot(10 + r, y, edge);
                    if y == 0 || y == 15 || (y < 8 && y > tick % 8) || (y >= 8 && y > 14 - tick % 8)
                    {
                        self.rect(10 - r, y, r * 2, 1, SAND);
                    }
                }
                self.rect(10, 8, 1, 6, SAND);
            }
            3 => {
                let k = (tick / 4) % 2;
                for y in 0..16i32 {
                    let r = if y < 4 {
                        10 - y / 2
                    } else {
                        10 - (y - 8).abs() / 3
                    };
                    self.rect(11 - r, y, 2 * r, 1, ICE);
                    self.rect(
                        13 - r,
                        y,
                        2 * r - 4,
                        1,
                        if (y < 4) == (k == 0) {
                            [255, 78, 158]
                        } else {
                            [154, 235, 18]
                        },
                    );
                }
                self.rect(6, 7, 10, 5, [255, 73, 125]);
                for x in [6, 14] {
                    self.rect(x, 4, 2, 2, INK);
                }
                self.rect(8, 8, 6, 1, WHITE);
            }
            4 => {
                for y in 0..16i32 {
                    let r = 8 - (y - 7).abs().saturating_sub(5).max(0);
                    self.rect(11 - r, y, 2 * r, 1, if tick % 6 < 3 { RED } else { WHITE });
                    if (1..15).contains(&y) {
                        self.rect(12 - r, y, 2 * r - 2, 1, INK);
                    }
                    if (2..13).contains(&y) {
                        self.rect(13 - r, y, 2 * r - 4, 1, [10, 210, 207]);
                    }
                }
                for (x, y, c) in [(2, 14, RED), (21, 3, SAND), (21, 10, GREEN)] {
                    for i in 0..4 {
                        let t = TAU * i as f32 / 4. + tick as f32 * 0.3;
                        self.dot(
                            x + (1.6 * t.cos()).round() as i32,
                            y + (1.6 * t.sin()).round() as i32,
                            c,
                        );
                    }
                }
            }
            5 => {
                for x in 3..19 {
                    let y = 8 + (2.2 * (x as f32 * 0.45 + tick as f32 * 0.45).sin()).round() as i32;
                    self.rect(x, y - 2, 1, 5, GREEN);
                    self.rect(x, y - 1, 1, 3, BLUE);
                }
                self.dot(tick % 16 + 3, 4, RED);
            }
            6 => {
                let x = 2 + (tick - 12).abs();
                self.rect(6, 0, 8, 4, BLUE);
                self.rect(7, 1, 6, 2, INK);
                self.rect(x, 8, 5, 8, RED);
                self.rect(x + 1, 9, 3, 6, INK);
                for i in 0..4 {
                    self.dot(7 + (tick + i * 3) % 6, 5 + (i + tick) % 7, WHITE);
                }
            }
            7 => {
                let colors = [BLUE, WHITE, ICE, GREEN, SAND, RED, [180, 64, 255]];
                for y in 0..16 {
                    for x in 0..64 {
                        if !(2..62).contains(&x) || !(2..14).contains(&y) {
                            self.dot(
                                x,
                                y,
                                colors[((x + tick * 2 + 2 * y) / 4) as usize % colors.len()],
                            );
                        }
                    }
                }
            }
            _ => {
                self.rect(0, 0, 64, 16, [22, 40, 67]);
                for x in 0..18i32 {
                    for y in 0..16i32 {
                        let d = (2 * x - 17).pow(2) + (2 * y - 15).pow(2);
                        if d < 253 {
                            self.dot(x + 3, y, if d > 167 { RED } else { WHITE });
                        }
                    }
                }
                for (turn, len) in [
                    (
                        (now.hour() % 12) as f32 / 12. + now.minute() as f32 / 720.,
                        4,
                    ),
                    (now.minute() as f32 / 60., 6),
                ] {
                    let t = TAU * turn;
                    for i in 0..=len {
                        self.dot(
                            12 + (i as f32 * t.sin()).round() as i32,
                            8 - (i as f32 * t.cos()).round() as i32,
                            INK,
                        );
                    }
                }
                for x in [0, 62] {
                    for y in [0, 14] {
                        self.rect(x, y, 2, 2, RED);
                    }
                }
            }
        }
    }
}

pub(super) fn paint(
    pixels: &mut [[u8; 4]],
    (w, h): (u32, u32),
    style: u8,
    hour24: bool,
    date: bool,
    ms: u64,
    now: NaiveDateTime,
) {
    let mut f = Face([[0; 4]; 1024]);
    f.sprite(style, ms, now);
    let color = [GREEN, SAND, ICE, RED, [86, 255, 12], BLUE, BLUE, WHITE][style as usize - 1];
    let x = match style {
        7 => 12,
        3 | 4 | 8 => 24,
        _ => 22,
    };
    if date && ms % 10000 < 5000 {
        crate::draw_label(
            &mut f.0,
            64,
            (x, 2, 64 - x, 12),
            &now.format("%a %m.%d").to_string().to_uppercase(),
            color,
        );
    } else {
        let hour = if hour24 { now.hour() } else { now.hour12().1 };
        let m = now.minute();
        let x = x as i32;
        for (offset, n) in [(0, hour / 10), (10, hour % 10), (23, m / 10), (32, m % 10)] {
            f.digit(
                x + offset,
                n,
                if style == 7 { 10 } else { 14 },
                style,
                color,
            );
        }
        if now.second().is_multiple_of(2) {
            for y in [5, 9] {
                f.rect(x + 19, y, 2, 2, color);
            }
        }
    }
    if (w, h) == (64, 16) {
        pixels.copy_from_slice(&f.0);
        return;
    }
    let scale = (w as f32 / 64.).min(h as f32 / 16.);
    let width = ((64. * scale).round() as u32).max(1);
    let height = ((16. * scale).round() as u32).max(1);
    for y in 0..height {
        for x in 0..width {
            let dest = (y + (h - height) / 2) * w + x + (w - width) / 2;
            pixels[dest as usize] = f.0[((y * 16 / height) * 64 + x * 64 / width) as usize];
        }
    }
}

#[test]
fn eight_distinct_faces_track_local_time_and_format() {
    let now = chrono::NaiveDate::from_ymd_opt(2026, 12, 18)
        .unwrap()
        .and_hms_opt(15, 33, 58)
        .unwrap();
    let render = |style, hour24, date, now| {
        let mut pixels = vec![[0; 4]; 1024];
        paint(&mut pixels, (64, 16), style, hour24, date, 0, now);
        pixels
    };
    let mut faces = std::collections::HashSet::new();
    for style in 1..=8 {
        let frame = render(style, true, false, now);
        assert_ne!(frame, render(style, false, false, now));
        assert_ne!(frame, render(style, true, true, now));
        assert_ne!(
            frame,
            render(style, true, false, now + chrono::Duration::minutes(1))
        );
        assert!(faces.insert(frame));
    }
}
