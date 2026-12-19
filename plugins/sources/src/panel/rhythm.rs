type Color = [u8; 3];

const RED: Color = [255, 0, 0];
const YELLOW: Color = [255, 222, 0];
const GREEN: Color = [0, 255, 0];
const CYAN: Color = [0, 255, 255];
const BLUE: Color = [0, 48, 255];
const PINK: Color = [255, 0, 130];
const PURPLE: Color = [150, 0, 255];

const RAINBOW: [Color; 11] = [
    RED,
    [255, 84, 0],
    [255, 170, 0],
    YELLOW,
    [140, 255, 0],
    GREEN,
    [0, 255, 130],
    CYAN,
    [0, 148, 255],
    BLUE,
    PURPLE,
];
const SPECTRUM: [Color; 11] = [
    BLUE,
    [0, 150, 255],
    CYAN,
    [74, 30, 255],
    PURPLE,
    [240, 0, 255],
    PINK,
    [255, 74, 0],
    YELLOW,
    [145, 255, 0],
    GREEN,
];
const SUNSET: [Color; 11] = [
    YELLOW,
    [255, 160, 0],
    [255, 84, 0],
    RED,
    PINK,
    [238, 0, 255],
    PURPLE,
    [80, 40, 255],
    CYAN,
    [0, 148, 255],
    BLUE,
];
const NEON: [Color; 11] = [
    PINK,
    [255, 0, 195],
    [240, 0, 255],
    [210, 0, 255],
    PURPLE,
    [80, 0, 255],
    [50, 124, 255],
    CYAN,
    [0, 190, 255],
    [0, 120, 255],
    BLUE,
];

pub(super) fn bars(
    pixels: &mut [[u8; 4]],
    (w, h): (u32, u32),
    style: u8,
    levels: &[u8],
    frame: Option<u8>,
) {
    let (w, h) = (w as usize, h as usize);
    for x in 0..w {
        let col = x * 64 / w;
        if let Some(frame) = frame {
            if col % 4 < 2 {
                let (top, height, color) = if style == 0 {
                    wave(frame as usize, col / 4)
                } else {
                    markers(frame as usize, col / 4)
                };
                for y in top * h / 16..(top + height) * h / 16 {
                    let [r, g, b] = color;
                    pixels[y * w + x] = [r, g, b, 255];
                }
            }
            continue;
        }
        if col >= 63 || (style != 1 && col % 3 == 2) {
            continue;
        }
        let band = (col / 3).abs_diff(10);
        let level = usize::from(levels[band]);
        let half = level.div_ceil(2);
        let (top, end) = if style == 3 {
            (16 - level, 16)
        } else {
            (8 - half, 8 + half)
        };
        for y in top * h / 16..end * h / 16 {
            let row = y * 16 / h;
            let [r, g, b] = match style {
                1 => RAINBOW[(7 - row.min(15 - row)) * 10 / 7],
                2 => SPECTRUM[band],
                3 => SUNSET[band],
                4 => NEON[band],
                _ => RAINBOW[band],
            };
            pixels[y * w + x] = [r, g, b, 255];
        }
    }
}

fn wave(frame: usize, column: usize) -> (usize, usize, Color) {
    const HEIGHTS: [&[u8; 14]; 8] = [
        b"44432111223444",
        b"44443211112334",
        b"34444432111222",
        b"22344444432111",
        b"11223444444321",
        b"21112234444443",
        b"32111223444444",
        b"43211122344444",
    ];
    let (left, right) = [(8, 10), (4, 0), (0, 3), (12, 7)][frame % 4];
    match column {
        0 => (14 - left, 2, CYAN),
        15 => (14 - right, 2, CYAN),
        _ => {
            let height = 4 * usize::from(HEIGHTS[frame][column - 1] - b'0');
            (16 - height, height, RAINBOW[(column - 1) * 10 / 13])
        }
    }
}

fn markers(frame: usize, column: usize) -> (usize, usize, Color) {
    // Each digit gives the top quarter of a marker. A dot leaves the column blank.
    const TOPS: [&[u8; 16]; 8] = [
        b"2121212121212121",
        b"2020202020202020",
        b"1012321012321012",
        b"1032321012323012",
        b"10..0123....3210",
        b"20.0.02.2.20.0.0",
        b"212.02.020.20.21",
        b"0202020202020202",
    ];
    let top = TOPS[frame][column];
    if top == b'.' {
        return (0, 0, YELLOW);
    }
    let height = match (frame, column) {
        (6, 1 | 8 | 15) => 4,
        (1 | 5 | 6 | 7, _) => 8,
        _ => 4,
    };
    let color = match (frame, column) {
        (0, _) if column % 2 == 1 => GREEN,
        (3, 2 | 12) | (5, 3 | 13) | (6, 0..=2 | 14 | 15) | (7, 1..=3 | 11..=13) => BLUE,
        (3, 7) | (5, 8) | (6, 7..=9) | (7, 6..=8) => RED,
        (5..=7, _) => GREEN,
        _ => YELLOW,
    };
    (usize::from(top - b'0') * 4, height, color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_bands_and_bottom_bars_use_different_steps() {
        for level in 0..=15 {
            let mut levels = [0; 11];
            levels[1] = level;
            for style in 0..=4 {
                let mut pixels = [[0; 4]; 1024];
                bars(&mut pixels, (64, 16), style, &levels, None);
                for (y, row) in pixels.as_chunks::<64>().0.iter().enumerate() {
                    let lit = if style == 3 {
                        y >= 16 - usize::from(level)
                    } else {
                        (2 * y + 1).abs_diff(16) <= usize::from(level)
                    };
                    assert_eq!(row[27], row[33]);
                    assert_eq!(row[27][3] != 0, lit);
                    assert_eq!(row[29][3] != 0, lit && style == 1);
                    assert_eq!(row[30], [0; 4]);
                }
            }
        }
    }

    #[test]
    fn full_height_rainbow_rotates_from_columns_to_rows() {
        let mut pixels = [[0; 4]; 1024];
        bars(&mut pixels, (64, 16), 0, &[15; 11], None);
        assert_eq!(pixels[0][..3], PURPLE);
        assert_eq!(pixels[30][..3], RED);
        assert_eq!(pixels[32], [0; 4]);
        bars(&mut pixels, (64, 16), 1, &[15; 11], None);
        for x in 0..63 {
            assert_eq!(pixels[x][..3], PURPLE);
            assert_eq!(pixels[7 * 64 + x][..3], RED);
            for y in 0..8 {
                assert_eq!(pixels[y * 64 + x], pixels[(15 - y) * 64 + x]);
            }
        }
    }

    #[test]
    fn every_frame_has_its_own_layout_at_both_sizes() {
        let expected = [
            [320, 304, 304, 320, 320, 320, 320, 320],
            [128, 256, 128, 128, 80, 160, 168, 256],
        ];
        for size in [(64, 16), (32, 32)] {
            let mut seen = std::collections::HashSet::new();
            for (style, counts) in expected.iter().enumerate() {
                for (frame, count) in counts.iter().enumerate() {
                    let mut pixels = vec![[0; 4]; 1024];
                    bars(&mut pixels, size, style as u8, &[], Some(frame as u8));
                    assert_eq!(pixels.iter().filter(|p| p[3] != 0).count(), *count);
                    assert!(seen.insert(pixels));
                }
            }
        }
    }

    #[test]
    fn wave_and_markers_keep_edge_accents_and_gaps() {
        let mut pixels = [[0; 4]; 1024];
        bars(&mut pixels, (64, 16), 0, &[], Some(0));
        assert_eq!(pixels[6 * 64][..3], CYAN);
        assert_eq!(pixels[4 * 64 + 60][..3], CYAN);
        assert_eq!(pixels[4][..3], RED);
        assert_eq!(pixels[56][..3], PURPLE);
        assert_eq!(pixels[6], [0; 4]);
        let mut pixels = [[0; 4]; 1024];
        bars(&mut pixels, (64, 16), 1, &[], Some(6));
        assert_eq!(pixels[4 * 64 + 4][..3], BLUE);
        assert_eq!(pixels[8 * 64 + 32][..3], RED);
        assert_eq!(pixels[12 * 64 + 32], [0; 4]);
        assert!(
            pixels
                .as_chunks::<64>()
                .0
                .iter()
                .all(|row| row[12] == [0; 4])
        );
    }
}
