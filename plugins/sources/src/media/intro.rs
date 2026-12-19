use super::Media;

impl Media {
    pub(super) fn intro_offset(&self) -> u64 {
        let mut ms = 0;
        for frame in &self.frames {
            if ms > 800 {
                break;
            }
            if ms >= frame.end_ms {
                continue;
            }
            if frame.rgba.as_chunks::<4>().0.iter().any(|pixel| {
                let alpha = u16::from(pixel[3]);
                pixel[..3]
                    .iter()
                    .any(|&v| (u16::from(v) * alpha + 127) / 255 > 16)
            }) {
                return ms;
            }
            ms = frame.end_ms.next_multiple_of(50);
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::PreparedFrame;
    use pixel_core::Source;

    fn clip(frames: &[(u64, [u8; 4])]) -> Media {
        let frames = frames
            .iter()
            .map(|&(end_ms, color)| PreparedFrame {
                end_ms,
                rgba: color.to_vec(),
            })
            .collect();
        Media {
            frames,
            repeat: false,
            start_ms: 0,
        }
    }

    const BLACK: [u8; 4] = [0, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 17, 0, 255];

    #[test]
    fn lead_in_probes_visible_channels_every_50_ms_through_800_ms() {
        let mut media = clip(&[
            (50, [16, 16, 16, 255]),
            (100, [255, 255, 255, 0]),
            (150, [255, 255, 255, 16]),
            (780, BLACK),
            (900, GREEN),
        ]);
        assert_eq!(media.intro_offset(), 800);
        media.frames[3].end_ms = 801;
        assert_eq!(media.intro_offset(), 0);
        assert_eq!(clip(&[(200, BLACK), (300, BLACK)]).intro_offset(), 0);
        assert_eq!(clip(&[(100, GREEN), (200, BLACK)]).intro_offset(), 0);
        assert_eq!(
            clip(&[(105, BLACK), (145, GREEN), (210, BLACK)]).intro_offset(),
            0
        );
    }

    #[test]
    fn lead_in_offsets_the_playhead_without_moving_loop_boundaries_or_overflowing() {
        let mut media = clip(&[(75, BLACK), (200, GREEN), (400, [255; 4])]);
        media.start_ms = media.intro_offset();
        let mut pixel = [[0; 4]];
        assert_eq!(media.duration_ms(), Some(300));
        for (ms, color) in [
            (0, GREEN),
            (99, GREEN),
            (100, [255; 4]),
            (u64::MAX, [255; 4]),
        ] {
            media.paint(ms, &mut pixel);
            assert_eq!(pixel[0], color);
        }
        media.repeat = true;
        assert_eq!(media.loop_duration_ms(), Some(400));
        for (ms, color) in [
            (299, [255; 4]),
            (300, BLACK),
            (400, GREEN),
            (u64::MAX, GREEN),
        ] {
            media.paint(ms, &mut pixel);
            assert_eq!(pixel[0], color);
        }
    }
}
