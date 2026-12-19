pub(super) struct Badge([u16; 9], [u8; 3]);

impl Badge {
    pub fn draw(&self, pixels: &mut [[u8; 4]], w: u32, (left, top): (u32, u32), edge: u32) {
        let [r, g, b] = self.1;
        for y in 0..edge {
            let row = self.0[((2 * y + 1) * 9 / (2 * edge)) as usize];
            for x in 0..edge {
                if row & (256 >> ((2 * x + 1) * 9 / (2 * edge))) != 0 {
                    pixels[((top + y) * w + left + x) as usize] = [r, g, b, 255];
                }
            }
        }
    }
}

pub(super) fn platform(index: usize, accent: Option<[u8; 3]>, large: bool) -> Badge {
    let (mask, color) = match index {
        0 => (
            [0, 0x0fe, 0x1ff, 0x1df, 0x1c7, 0x1df, 0x1ff, 0x0fe, 0],
            [255, 54, 54],
        ),
        1 => (
            [
                0x0ff, 0x181, 0x195, 0x195, 0x181, 0x183, 0x1fe, 0x070, 0x060,
            ],
            [174, 120, 255],
        ),
        2 => (
            [
                0x07c, 0x082, 0x13d, 0x145, 0x145, 0x145, 0x139, 0x082, 0x07c,
            ],
            [244, 101, 161],
        ),
        _ => (
            [
                0x018, 0x01c, 0x01f, 0x01b, 0x078, 0x0d8, 0x0d8, 0x0f8, 0x070,
            ],
            [104, 237, 225],
        ),
    };
    Badge(
        mask,
        if large {
            [255, 211, 77]
        } else {
            accent.unwrap_or(color)
        },
    )
}

pub(super) fn weather(code: u8, day: bool) -> Badge {
    let gold = [255, 211, 77];
    let blue = [94, 191, 255];
    match code {
        0 if day => Badge([16, 130, 56, 124, 381, 124, 56, 130, 16], gold),
        0 => Badge([60, 112, 224, 224, 224, 241, 127, 62, 0], [215, 218, 255]),
        1 | 2 => Badge([16, 36, 112, 112, 12, 30, 127, 255, 126], gold),
        45 | 48 => Badge([0, 126, 0, 504, 0, 255, 0, 252, 0], [179, 194, 228]),
        51..=67 | 80..=82 => Badge([56, 124, 254, 511, 254, 0, 73, 146, 0], blue),
        71..=77 | 85 | 86 => Badge([16, 146, 84, 56, 511, 56, 84, 146, 16], [200, 246, 255]),
        95 | 96 | 99 => Badge([56, 124, 254, 511, 254, 48, 124, 24, 32], gold),
        _ => Badge([0, 0, 56, 124, 254, 511, 511, 254, 0], [177, 203, 233]),
    }
}
