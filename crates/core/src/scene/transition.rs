use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionStyle {
    #[default]
    Cut,
    Fade,
    Wipe,
    Dissolve,
    WipeLeft,
    WipeUp,
    WipeDown,
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transition {
    pub style: TransitionStyle,
    pub duration_ms: u64,
}

impl Default for Transition {
    fn default() -> Self {
        Self {
            style: TransitionStyle::Cut,
            duration_ms: 500,
        }
    }
}

impl Transition {
    pub fn active(&self) -> bool {
        self.style != TransitionStyle::Cut && self.duration_ms > 0
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn apply(&self, ms: u64, width: u32, previous: &[[u8; 3]], next: &mut [[u8; 3]]) {
        let duration = self.duration_ms.min(10_000);
        if !self.active() || ms >= duration || width == 0 {
            return;
        }
        use TransitionStyle::*;
        let width = width as usize;
        match self.style {
            Cut => (),
            Fade => {
                for (from, to) in previous.iter().zip(next) {
                    for (dst, src) in to.iter_mut().zip(from) {
                        *dst = ((u64::from(*src) * (duration - ms)
                            + u64::from(*dst) * ms
                            + duration / 2)
                            / duration) as u8;
                    }
                }
            }
            Wipe | WipeLeft | WipeUp | WipeDown => {
                let vertical = matches!(self.style, WipeUp | WipeDown);
                let reverse = matches!(self.style, WipeLeft | WipeUp);
                let extent = if vertical {
                    next.len().div_ceil(width)
                } else {
                    width
                };
                let revealed = (ms * extent as u64).div_ceil(duration) as usize;
                for (i, (from, to)) in previous.iter().zip(next).enumerate() {
                    let pos = if vertical { i / width } else { i % width };
                    let pos = if reverse { extent - 1 - pos } else { pos };
                    if pos >= revealed {
                        *to = *from;
                    }
                }
            }
            SlideLeft | SlideRight | SlideUp | SlideDown => {
                if next.is_empty()
                    || previous.len() != next.len()
                    || !next.len().is_multiple_of(width)
                {
                    return;
                }
                let vertical = matches!(self.style, SlideUp | SlideDown);
                let stride = if vertical { width } else { 1 };
                let span = if vertical { next.len() } else { width };
                let moved = (ms * (span / stride) as u64 / duration) as usize * stride;
                let kept = span - moved;
                // Move incoming pixels first so the two frames can share the output buffer.
                for (from, to) in previous.chunks_exact(span).zip(next.chunks_exact_mut(span)) {
                    if matches!(self.style, SlideLeft | SlideUp) {
                        to.copy_within(..moved, kept);
                        to[..kept].copy_from_slice(&from[moved..]);
                    } else {
                        to.copy_within(kept.., 0);
                        to[moved..].copy_from_slice(&from[..kept]);
                    }
                }
            }
            Dissolve => {
                for (i, (from, to)) in previous.iter().zip(next).enumerate() {
                    // A fixed threshold per pixel keeps seeks and sampled clips identical.
                    let mut x = (i as u32).wrapping_add(1).wrapping_mul(0x9e3779b9);
                    x = (x ^ (x >> 16)).wrapping_mul(0x85ebca6b);
                    if u64::from(x) * duration >= ms << 32 {
                        *to = *from;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Transition, TransitionStyle::*};

    #[test]
    fn slides_move_both_frames_and_wipes_reveal_stationary_pixels() {
        let old = [1, 2, 3, 4, 5, 6, 7, 8].map(|n| [n; 3]);
        let new = [11, 12, 13, 14, 15, 16, 17, 18].map(|n| [n; 3]);
        for (style, expected) in [
            (Wipe, [11, 12, 3, 4, 15, 16, 7, 8]),
            (WipeLeft, [1, 2, 13, 14, 5, 6, 17, 18]),
            (WipeUp, [1, 2, 3, 4, 15, 16, 17, 18]),
            (WipeDown, [11, 12, 13, 14, 5, 6, 7, 8]),
            (SlideLeft, [3, 4, 11, 12, 7, 8, 15, 16]),
            (SlideRight, [13, 14, 1, 2, 17, 18, 5, 6]),
            (SlideUp, [5, 6, 7, 8, 11, 12, 13, 14]),
            (SlideDown, [15, 16, 17, 18, 1, 2, 3, 4]),
        ] {
            let transition = Transition {
                style,
                duration_ms: 500,
            };
            let saved = serde_json::to_string(&transition).unwrap();
            let restored: Transition = serde_json::from_str(&saved).unwrap();
            assert_eq!(restored, transition);
            for (ms, pixels) in [
                (0, old),
                (500, new),
                (250, expected.map(|n| [n; 3])),
                (u64::MAX, new),
            ] {
                let mut frame = new;
                restored.apply(ms, 4, &old, &mut frame);
                assert_eq!(frame, pixels, "{style:?} {ms}");
            }
        }
    }

    #[test]
    fn old_wipe_keeps_its_fractional_edge_and_slides_never_cross_row_boundaries() {
        let mut transition: Transition =
            serde_json::from_str(r#"{"style":"Wipe","duration_ms":1000}"#).unwrap();
        let old = [1, 2, 3, 4, 5, 6].map(|n| [n; 3]);
        let new = [11, 12, 13, 14, 15, 16].map(|n| [n; 3]);
        let mut frame = new;
        transition.apply(500, 3, &old, &mut frame);
        assert_eq!(frame, [11, 12, 3, 14, 15, 6].map(|n| [n; 3]));
        transition.style = SlideRight;
        let mut frame = new;
        transition.apply(500, 3, &old, &mut frame);
        assert_eq!(frame, [13, 1, 2, 16, 4, 5].map(|n| [n; 3]));
        let mut frame = new;
        transition.apply(500, 0, &old, &mut frame);
        transition.apply(500, 3, &old[..3], &mut frame);
        transition.apply(500, 4, &old, &mut frame);
        assert_eq!(frame, new);
        transition.duration_ms = u64::MAX;
        transition.apply(10_000, 3, &old, &mut frame);
        assert_eq!(frame, new);
    }
}
