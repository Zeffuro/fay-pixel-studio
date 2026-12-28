use super::{Interrupt, SequenceEnd};
use pixel_core::Scene;
use std::collections::VecDeque;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, SystemTime};

pub struct ScheduleRun {
    pub(super) cues: Vec<Interrupt>,
    pub(super) calendar: Option<Arc<CalendarStatus>>,
    protect: bool,
}

impl From<Vec<Interrupt>> for ScheduleRun {
    fn from(cues: Vec<Interrupt>) -> Self {
        Self {
            cues,
            calendar: None,
            protect: false,
        }
    }
}

impl ScheduleRun {
    pub fn calendar(cues: Vec<Interrupt>, start: SystemTime, protect: bool) -> Self {
        Self {
            cues,
            calendar: Some(Arc::new(CalendarStatus {
                start: OnceLock::from(start),
                ..Default::default()
            })),
            protect,
        }
    }

    pub fn preload_loops(&self) -> Option<Arc<CalendarStatus>> {
        let batch = self.calendar.as_ref()?;
        batch.preload.store(true, Ordering::Relaxed);
        Some(batch.clone())
    }

    pub fn rehearsal(cues: Vec<Interrupt>) -> (Self, Arc<CalendarStatus>) {
        let clock = Arc::new(CalendarStatus {
            preload: AtomicBool::new(true),
            ..Default::default()
        });
        (
            Self {
                cues,
                calendar: Some(clock.clone()),
                protect: true,
            },
            clock,
        )
    }

    pub(in crate::playback) fn queue(self) -> VecDeque<(Arc<Scheduled>, SequenceEnd)> {
        let mut offset = Duration::ZERO;
        self.cues
            .into_iter()
            .map(|cue| {
                let item = Scheduled {
                    batch: self.calendar.clone(),
                    scene: cue.scene,
                    duration_ms: cue.duration_ms,
                    offset,
                    protect: self.protect,
                };
                offset += Duration::from_millis(cue.duration_ms);
                (Arc::new(item), SequenceEnd::Direct)
            })
            .collect()
    }
}

#[derive(Default)]
pub struct CalendarStatus {
    pub(super) start: OnceLock<SystemTime>,
    pub(super) preload: AtomicBool,
    pub(super) failed: AtomicBool,
}

impl CalendarStatus {
    pub fn elapsed(&self) -> Option<Duration> {
        self.start.get().map(|t| t.elapsed().unwrap_or_default())
    }

    pub fn preload_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}

pub(in crate::playback) struct Scheduled {
    pub(super) batch: Option<Arc<CalendarStatus>>,
    pub(in crate::playback) scene: Scene,
    pub(super) duration_ms: u64,
    offset: Duration,
    pub(super) protect: bool,
}

impl Scheduled {
    pub(super) fn start(&self) -> Option<SystemTime> {
        self.batch
            .as_ref()?
            .start
            .get_or_init(SystemTime::now)
            .checked_add(self.offset)
    }

    pub(super) fn same_batch(&self, other: &Self) -> bool {
        matches!((&self.batch, &other.batch), (Some(a), Some(b)) if Arc::ptr_eq(a,b))
    }
}
