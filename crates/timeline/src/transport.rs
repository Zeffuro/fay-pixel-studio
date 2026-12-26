use crate::{MAX_CUES, Sequence};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlertPolicy {
    Interrupt,
    WaitForCue,
    IgnoreDuringPlayback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackKind {
    Base,
    Scheduled,
    Alert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position<'a> {
    pub scene_id: &'a str,
    pub elapsed_ms: u64,
    pub duration_ms: u64,
    pub index: usize,
    pub kind: PlaybackKind,
}

#[derive(Debug)]
struct Cursor {
    sequence: Sequence,
    minimum_ms: u64,
    requested_offset: Option<u64>,
    index: usize,
    elapsed_ms: u64,
    paused: bool,
}

impl Cursor {
    fn new(sequence: Sequence) -> Self {
        Self {
            sequence,
            minimum_ms: 0,
            requested_offset: None,
            index: 0,
            elapsed_ms: 0,
            paused: false,
        }
    }

    fn next(&mut self) -> bool {
        self.minimum_ms = 0;
        self.requested_offset = None;
        self.elapsed_ms = 0;
        self.index += 1;
        if self.index == self.sequence.items.len() {
            self.index = 0;
            return self.sequence.looped;
        }
        true
    }
}

#[derive(Debug, Default)]
pub struct Transport {
    base: Option<Cursor>,
    scheduled: Option<Cursor>,
    alert: Option<Cursor>,
    pending_schedules: VecDeque<Sequence>,
    pending_alerts: VecDeque<(AlertPolicy, Sequence)>,
    queued_cues: usize,
}

impl Transport {
    pub fn play(&mut self, sequence: Sequence) {
        if sequence.items.is_empty() {
            self.stop();
            return;
        }
        self.base = Some(Cursor::new(sequence));
        self.scheduled = None;
        self.dispatch(false);
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    pub fn set_looped(&mut self, looped: bool) {
        if let Some(base) = &mut self.base {
            base.sequence.looped = looped;
        }
    }

    pub fn schedule(&mut self, mut sequence: Sequence) -> bool {
        if !self.reserve(&sequence) {
            return false;
        }
        sequence.looped = false;
        self.pending_schedules.push_back(sequence);
        self.dispatch(false);
        true
    }

    pub fn alert(&mut self, mut sequence: Sequence, policy: AlertPolicy) -> bool {
        if policy == AlertPolicy::IgnoreDuringPlayback && self.active().is_some() {
            return false;
        }
        if !self.reserve(&sequence) {
            return false;
        }
        sequence.looped = false;
        self.pending_alerts.push_back((policy, sequence));
        self.dispatch(false);
        true
    }

    pub fn skip_alert(&mut self) {
        if self.alert.take().is_some() {
            self.dispatch(false);
        }
    }

    fn reserve(&mut self, sequence: &Sequence) -> bool {
        if sequence.items.is_empty() || self.queued_cues + sequence.items.len() > MAX_CUES {
            return false;
        }
        self.queued_cues += sequence.items.len();
        true
    }

    fn dispatch(&mut self, cue_ended: bool) {
        if self.alert.is_some() {
            return;
        }
        let allow_waiting = cue_ended || self.active().is_none();
        if let Some(index) = self
            .pending_alerts
            .iter()
            .position(|(policy, _)| allow_waiting || *policy != AlertPolicy::WaitForCue)
        {
            let (_, sequence) = self.pending_alerts.remove(index).unwrap();
            self.queued_cues -= sequence.items.len();
            self.alert = Some(Cursor::new(sequence));
        } else if self.scheduled.is_none()
            && let Some(sequence) = self.pending_schedules.pop_front()
        {
            self.queued_cues -= sequence.items.len();
            self.scheduled = Some(Cursor::new(sequence));
        }
    }

    fn active(&self) -> Option<(&Cursor, PlaybackKind)> {
        if let Some(cursor) = &self.alert {
            Some((cursor, PlaybackKind::Alert))
        } else if let Some(cursor) = &self.scheduled {
            Some((cursor, PlaybackKind::Scheduled))
        } else {
            self.base
                .as_ref()
                .map(|cursor| (cursor, PlaybackKind::Base))
        }
    }

    fn active_mut(&mut self) -> Option<&mut Cursor> {
        self.alert
            .as_mut()
            .or(self.scheduled.as_mut())
            .or(self.base.as_mut())
    }

    pub fn current_sequence(&self) -> Option<&Sequence> {
        self.active().map(|(cursor, _)| &cursor.sequence)
    }

    pub fn current(&self) -> Option<Position<'_>> {
        let (cursor, kind) = self.active()?;
        let item = &cursor.sequence.items[cursor.index];
        Some(Position {
            scene_id: &item.scene_id,
            elapsed_ms: cursor.elapsed_ms,
            duration_ms: item.duration_ms.max(cursor.minimum_ms),
            index: cursor.index,
            kind,
        })
    }

    pub fn extend_current(&mut self, minimum_ms: u64) {
        if let Some(cursor) = self.active_mut() {
            let item = &cursor.sequence.items[cursor.index];
            if item.capped {
                return;
            }
            cursor.minimum_ms = cursor.minimum_ms.max(minimum_ms.min(crate::MAX_MS));
            if let Some(offset) = cursor.requested_offset.take() {
                cursor.elapsed_ms = offset.min(item.duration_ms.max(cursor.minimum_ms) - 1);
            }
        }
    }

    pub fn is_paused(&self) -> bool {
        self.active().is_some_and(|(cursor, _)| cursor.paused)
    }

    pub fn is_playing(&self) -> bool {
        self.active().is_some_and(|(cursor, _)| !cursor.paused)
    }

    pub fn pause(&mut self) {
        if let Some(cursor) = self.active_mut() {
            cursor.paused = true;
        }
    }

    pub fn resume(&mut self) {
        if let Some(cursor) = self.active_mut() {
            cursor.paused = false;
        }
    }

    pub fn seek(&mut self, index: usize, offset_ms: u64) -> bool {
        let Some(cursor) = self.active_mut() else {
            return false;
        };
        let Some(clip) = cursor.sequence.items.get(index) else {
            return false;
        };
        if cursor.index != index {
            cursor.minimum_ms = 0;
        }
        cursor.index = index;
        cursor.requested_offset = Some(offset_ms);
        cursor.elapsed_ms =
            offset_ms.min(clip.duration_ms.max(cursor.minimum_ms).saturating_sub(1));
        true
    }

    pub fn next_cue(&mut self) {
        let was_alert = self.alert.is_some();
        let slot = if was_alert {
            &mut self.alert
        } else if self.scheduled.is_some() {
            &mut self.scheduled
        } else {
            &mut self.base
        };
        let Some(cursor) = slot else { return };
        if !cursor.next() {
            *slot = None;
        }
        self.dispatch(!was_alert);
    }

    pub fn advance(&mut self, mut delta_ms: u64) {
        while delta_ms > 0 {
            let can_skip_rounds = self.pending_alerts.is_empty();
            let Some(cursor) = self.active_mut() else {
                break;
            };
            if cursor.paused {
                break;
            }
            cursor.requested_offset = None;
            if cursor.sequence.looped && can_skip_rounds && cursor.minimum_ms == 0 {
                delta_ms %= cursor.sequence.duration_ms;
            }
            let remaining = cursor.sequence.items[cursor.index]
                .duration_ms
                .max(cursor.minimum_ms)
                - cursor.elapsed_ms;
            if delta_ms < remaining {
                cursor.elapsed_ms += delta_ms;
                break;
            }
            delta_ms -= remaining;
            self.next_cue();
        }
    }
}
