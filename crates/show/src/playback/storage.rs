use super::{EventOutput, Job, Shared, Snapshot};
use crate::Project;
use anyhow::{Context, Result, ensure};
use pixel_core::Registry;
use pixel_outputs::{ClipOutput, WireFrame};

pub type SlotFrames = Vec<(WireFrame, u16)>;

const ORDER_LIMIT: usize = 10;

pub(super) fn run(order: &[u8], head: usize) -> impl Iterator<Item = usize> + '_ {
    let n = order.len();
    (0..n.min(ORDER_LIMIT))
        .map(move |offset| (head + offset) % n)
        .take_while(|&i| order[i] != 0)
}

#[derive(Clone, Debug)]
pub struct SlotPlan {
    pub(super) order: Vec<u8>,
    mixed: bool,
    live: Vec<usize>,
    install: bool,
    prepared: Option<Vec<(usize, SlotFrames)>>,
    events: Vec<(u8, Option<SlotFrames>)>,
}

impl SlotPlan {
    pub fn install(order: Vec<u8>) -> Self {
        Self {
            order,
            mixed: false,
            live: vec![],
            install: true,
            prepared: None,
            events: vec![],
        }
    }

    pub fn recall(order: Vec<u8>) -> Self {
        Self {
            order,
            mixed: false,
            live: vec![],
            install: false,
            prepared: None,
            events: vec![],
        }
    }

    pub fn sync(order: Vec<u8>, updates: Vec<(usize, SlotFrames)>) -> Self {
        Self {
            order,
            mixed: false,
            live: vec![],
            install: false,
            prepared: Some(updates),
            events: vec![],
        }
    }

    pub fn mixed(slots: Vec<Option<u8>>, updates: Vec<(usize, SlotFrames)>) -> Self {
        let mut plan = Self::sync(
            slots.into_iter().map(Option::unwrap_or_default).collect(),
            updates,
        );
        plan.mixed = true;
        plan
    }

    pub(super) fn stored(&self, index: usize) -> bool {
        self.order.get(index).is_some_and(|&n| n != 0)
    }

    pub fn with_live_frames(mut self, mut indices: Vec<usize>) -> Self {
        indices.sort_unstable();
        self.live = indices;
        self
    }

    pub(super) fn exits_to_live(&self, index: usize, looped: bool) -> bool {
        if self.live.is_empty() || !self.stored(index) {
            return false;
        }
        let next = if looped && index + 1 == self.order.len() {
            0
        } else {
            index + 1
        };
        self.order.get(next) == Some(&0) && self.live.binary_search(&next).is_ok()
    }

    pub fn with_events(mut self, slots: Vec<(u8, Option<SlotFrames>)>) -> Self {
        self.events = slots;
        self
    }

    pub fn order(&self) -> &[u8] {
        &self.order
    }

    pub(super) fn describe(&self, snapshot: &mut Snapshot) {
        let mut occupied = [false; ORDER_LIMIT + 1];
        for &slot in &self.order {
            occupied[slot as usize] = true;
        }
        snapshot.slot_count =
            occupied[1..].iter().filter(|&&used| used).count() + self.events.len();
        snapshot.slot_writes = self.write_count();
        snapshot.slot_order.clone_from(&self.order);
        snapshot.event_slots = self.events.iter().map(|(slot, _)| *slot).collect();
    }

    pub fn write_count(&self) -> usize {
        self.prepared
            .as_ref()
            .map_or_else(|| if self.install { self.order.len() } else { 0 }, Vec::len)
            + self
                .events
                .iter()
                .filter(|(_, frames)| frames.is_some())
                .count()
    }

    pub fn check(&self, project: &Project) -> Result<()> {
        let sequence = project.sequence()?;
        ensure!(
            !project.playlist().transition.active(),
            "Scene transitions require rendered playback"
        );
        let (w, h) = project.wall()?.size();
        ensure!(
            project.panels.len() == 1 && w * h <= 1024,
            "Expected one small panel"
        );
        ensure!(
            sequence.looped() && self.order.len() == sequence.items().len(),
            "Expected a looping playlist with one slot per cue"
        );
        ensure!(self.order.iter().any(|&slot| slot != 0), "No stored cues");
        for (i, &slot) in self.order.iter().enumerate() {
            if self.mixed && slot == 0 {
                continue;
            }
            ensure!(
                (1..=10).contains(&slot) && (!self.install || !self.order[..i].contains(&slot)),
                "Invalid or duplicate slot"
            );
            ensure!(
                (10..=10_000).contains(&sequence.items()[i].duration_ms)
                    && sequence.items()[i].duration_ms.is_multiple_of(10),
                "Stored clips require 10 ms steps up to 10 seconds"
            );
        }
        for (i, (slot, update)) in self.events.iter().enumerate() {
            ensure!(
                (1..=10).contains(slot)
                    && !self.order.contains(slot)
                    && !self.events[..i].iter().any(|(other, _)| other == slot),
                "Invalid or occupied event slot"
            );
            ensure!(
                update.as_ref().is_none_or(|frames| !frames.is_empty()),
                "Empty event clip"
            );
        }
        if let Some(updates) = &self.prepared {
            let mut used = [false; 11];
            for (index, frames) in updates {
                let slot = *self.order.get(*index).context("Unknown cue")? as usize;
                ensure!(
                    slot != 0 && !used[slot] && !frames.is_empty(),
                    "Invalid slot update"
                );
                used[slot] = true;
            }
        }
        Ok(())
    }

    pub(super) fn start(&self, output: &mut dyn ClipOutput, index: usize) -> Result<()> {
        let order: Vec<_> = run(&self.order, index).map(|i| self.order[i]).collect();
        ensure!(!order.is_empty(), "Cannot recall a live cue");
        output
            .play_slots(&order)
            .map_err(crate::playback::OutputFailure)?;
        Ok(())
    }
}

impl Job {
    pub(super) fn prepare_slots(
        &mut self,
        registry: &Registry,
        shared: &Shared,
        output: &mut dyn ClipOutput,
        touched: &mut bool,
        snapshot: &mut Snapshot,
    ) -> Result<()> {
        let Some(plan) = &mut self.slots else {
            return Ok(());
        };
        plan.describe(snapshot);
        let sequence = self.project.sequence()?;
        let name = |index: usize| {
            self.project.scenes[&sequence.items()[index].scene_id]
                .name
                .clone()
        };
        let mut uploads: Vec<_> = plan
            .prepared
            .take()
            .unwrap_or_default()
            .into_iter()
            .map(|(i, frames)| (plan.order[i], Some(i), name(i), frames))
            .collect();
        if plan.install {
            for (index, item) in sequence.items().iter().enumerate() {
                if shared.state.lock().unwrap().cancelled(self.id) {
                    return Ok(());
                }
                let scene = self.project.prepare(registry, &item.scene_id)?;
                let frames = crate::sample_from(&scene, &self.wall, 0, item.duration_ms)
                    .with_context(|| self.project.scenes[&item.scene_id].name.clone())?;
                uploads.push((plan.order[index], Some(index), name(index), frames));
            }
        }
        for (slot, update) in &mut plan.events {
            if let Some(frames) = update.take() {
                uploads.push((*slot, None, format!("Event slot {slot}"), frames));
            }
        }
        // Validate every exact frame set before overwriting the first persistent slot.
        for (slot, _, name, frames) in &uploads {
            if shared.state.lock().unwrap().cancelled(self.id) {
                return Ok(());
            }
            output
                .validate_slot(*slot, frames)
                .map_err(anyhow::Error::msg)
                .with_context(|| name.clone())?;
        }
        let mixed = plan.mixed;
        for (slot, index, name, frames) in uploads {
            {
                let mut state =
                    self.hold_blank(shared, snapshot, &mut EventOutput::Native(output, touched))?;
                if state.cancelled(self.id) {
                    return Ok(());
                }
                state.snapshot.blanked = false;
                state.snapshot.uploading = true;
                if let Some(index) = index {
                    state.snapshot.index = index;
                }
                state.snapshot.scene.clone_from(&name);
                state.snapshot.sent = snapshot.sent;
            }
            *touched = true;
            output
                .store_clip(slot, &frames)
                .map_err(crate::playback::OutputFailure)
                .with_context(|| format!("Slot {slot}: {name}"))?;
            snapshot.sent += 1;
        }
        if mixed {
            snapshot.slots_confirmed = true;
        }
        Ok(())
    }
}
impl super::Job {
    pub(super) fn leave_slots(
        &self,
        shared: &super::Shared,
        output: &mut dyn pixel_outputs::ClipOutput,
    ) -> bool {
        let Some(plan) = &self.slots else {
            return false;
        };
        if plan.mixed || plan.order.len() > ORDER_LIMIT {
            return false;
        }
        let state = shared.state.lock().unwrap();
        let s = &state.snapshot;
        if !state.closing
            || !state.keep_slots
            || state.blank
            || state.stopped
            || state.id != self.id
            || !s.slots_confirmed
        {
            return false;
        }
        if s.slots_active && (!s.uploading || s.starting_slot) && s.event.is_none() {
            return true;
        }
        let index = s.index;
        drop(state);
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| plan.start(output, index)))
            .is_ok_and(|r| r.is_ok())
    }
}
