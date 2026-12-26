use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionStyle {
    #[default]
    Cut,
    Fade,
    Wipe,
    Dissolve,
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
        for (i, (from, to)) in previous.iter().zip(next).enumerate() {
            match self.style {
                TransitionStyle::Cut => return,
                TransitionStyle::Fade => {
                    for (dst, src) in to.iter_mut().zip(from) {
                        *dst = ((u64::from(*src) * (duration - ms)
                            + u64::from(*dst) * ms
                            + duration / 2)
                            / duration) as u8;
                    }
                }
                TransitionStyle::Wipe => {
                    if u64::from(i as u32 % width) * duration >= ms * u64::from(width) {
                        *to = *from;
                    }
                }
                TransitionStyle::Dissolve => {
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
