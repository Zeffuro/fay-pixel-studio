use std::sync::{Arc, Mutex};

pub const DEFAULT_LEAD_MS: u16 = 550;

#[derive(Default)]
struct Samples {
    recent: [u16; 7],
    count: usize,
    manual: Option<u16>,
}

#[derive(Default, Clone)]
pub struct Handoff(Arc<Mutex<Samples>>);

impl Handoff {
    pub(super) fn set_manual(&self, ms: Option<u16>) {
        self.0.lock().unwrap().manual = ms.map(|v| v.min(1000));
    }

    pub(super) fn record(&self, ms: u128) {
        let mut s = self.0.lock().unwrap();
        let index = s.count % s.recent.len();
        s.recent[index] = ms.min(u16::MAX as u128) as u16;
        s.count += 1;
    }

    pub fn timing(&self) -> (u16, usize) {
        let s = self.0.lock().unwrap();
        if let Some(ms) = s.manual {
            return (ms, s.count);
        }
        if s.count < 3 {
            return (DEFAULT_LEAD_MS, s.count);
        }
        // Leave time for the render tick and for the panel to apply the acknowledged PNG.
        let mut sorted = s.recent;
        let n = s.count.min(sorted.len());
        sorted[..n].sort_unstable();
        let lead = sorted[(n - 1) * 3 / 4].saturating_add(150).clamp(350, 900);
        (lead, s.count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn estimate_needs_samples_resists_spikes_and_follows_recent_transfers() {
        let h = Handoff::default();
        for ms in [300, 320] {
            h.record(ms);
        }
        assert_eq!(h.timing(), (550, 2));
        h.record(4800);
        assert_eq!(h.timing(), (470, 3));
        for _ in 0..7 {
            h.record(10);
        }
        assert_eq!(h.timing().0, 350);
        for _ in 0..7 {
            h.record(1200);
        }
        assert_eq!(h.timing().0, 900);
        h.set_manual(Some(0));
        assert_eq!(h.timing().0, 0);
        h.set_manual(Some(65535));
        assert_eq!(h.timing().0, 1000);
    }
}
