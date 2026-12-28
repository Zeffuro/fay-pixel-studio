use super::{EventOutput, Job, Registry, Result, Scheduled, Shared, Snapshot, State};
use crate::playback::{OutputFailure, storage::SlotFrames};
use anyhow::Context;
use pixel_core::PreparedScene;
use pixel_outputs::Wall;
use std::sync::{Arc, atomic::Ordering};
use std::time::Duration;

pub(super) fn calendar_clip(
    scene: &PreparedScene,
    wall: &Wall,
    start_ms: u64,
    duration_ms: Option<u64>,
) -> SlotFrames {
    // Late joins follow wall time instead of restarting the animation.
    if start_ms < 250
        && !scene.requires_live_input()
        && !scene.holds_last_frame()
        && let Some(period @ 2_000..=10_000) = scene.loop_duration_ms()
        && duration_ms.is_some_and(|ms| ms.is_multiple_of(period))
    {
        return crate::sample(scene, wall, period).unwrap_or_default();
    }
    Vec::new()
}

impl Job {
    pub(super) fn preload_calendar(
        &self,
        registry: &Registry,
        shared: &Shared,
        snapshot: &mut Snapshot,
        output: &mut EventOutput<'_>,
        first: &Scheduled,
        valid: impl Fn(&State) -> bool,
    ) -> Result<()> {
        let (Some(batch), EventOutput::Native(panel, touched)) = (&first.batch, output) else {
            return Ok(());
        };
        if !batch.preload.swap(false, Ordering::Relaxed) || panel.managed_slots() == 0 {
            return Ok(());
        }
        // Never start a transfer in the final minutes of a real countdown.
        let enough_time = || {
            batch.elapsed().is_none_or(|elapsed| {
                Duration::from_millis(first.duration_ms).saturating_sub(elapsed)
                    >= Duration::from_secs(120)
            })
        };
        if !enough_time() {
            return Ok(());
        }
        let reserved: Vec<_> = (1..=panel.managed_slots())
            .filter(|s| snapshot.slot_order.contains(s) || snapshot.event_slots.contains(s))
            .collect();
        if reserved.len() == usize::from(panel.managed_slots()) {
            return Ok(());
        }
        let future: Vec<_> = shared
            .state
            .lock()
            .unwrap()
            .schedule
            .iter()
            .skip(1)
            .take_while(|(cue, _)| cue.same_batch(first))
            .take(16)
            .map(|(cue, _)| Arc::clone(cue))
            .collect();
        let mut clips = Vec::new();
        for (i, cue) in future.iter().enumerate() {
            if !valid(&shared.state.lock().unwrap()) {
                return Ok(());
            }
            if future[..i]
                .iter()
                .any(|old| old.scene == cue.scene && old.duration_ms == cue.duration_ms)
            {
                continue;
            }
            let Ok(scene) = cue.scene.prepare(registry, self.wall.size()) else {
                continue;
            };
            let frames = calendar_clip(&scene, &self.wall, 0, Some(cue.duration_ms));
            if frames.len() > 1 && panel.fits_clip(&frames) {
                clips.push(frames);
                if clips.len() == 3 {
                    break;
                }
            }
        }
        let writes = panel.preload_plan(&clips, &reserved);
        let mut used = reserved;
        for &(index, slot) in &writes {
            if !(1..=panel.managed_slots()).contains(&slot)
                || used.contains(&slot)
                || index >= clips.len()
                || panel.validate_slot(slot, &clips[index]).is_err()
            {
                return Ok(());
            }
            used.push(slot);
        }
        for (index, slot) in writes {
            {
                let mut state = shared.state.lock().unwrap();
                if !valid(&state) || !enough_time() {
                    break;
                }
                snapshot.event = Some(first.scene.name.clone());
                snapshot.live_scene = false;
                snapshot.recalled_slot = None;
                snapshot.scheduled = true;
                snapshot.slots_active = false;
                snapshot.uploading = true;
                state.snapshot = snapshot.clone();
            }
            **touched = true;
            panel
                .store_clip(slot, &clips[index])
                .inspect_err(|_| {
                    if valid(&shared.state.lock().unwrap()) {
                        batch.failed.store(true, Ordering::Release);
                    }
                })
                .map_err(OutputFailure)
                .with_context(|| format!("Calendar slot {slot}"))?;
            snapshot.sent += 1;
            snapshot.uploading = false;
        }
        Ok(())
    }
}
