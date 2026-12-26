use super::{EventOutput, Job, Shared, Snapshot};
use anyhow::{Context, Result};
use pixel_core::{Canvas, Registry};
use pixel_outputs::PanelProgram;
use pixel_outputs::{ClipOutput, WireFrame};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) struct Upload<'a> {
    frames: &'a [(WireFrame, u16)],
    once: bool,
}

impl<'a> Upload<'a> {
    pub(super) fn new(scene: &pixel_core::PreparedScene, frames: &'a [(WireFrame, u16)]) -> Self {
        Self {
            frames,
            once: frames.len() > 1 && scene.holds_last_frame(),
        }
    }

    pub(super) fn fits(&self, output: &dyn ClipOutput) -> bool {
        if self.once {
            output.fits_once(self.frames)
        } else {
            output.fits_clip(self.frames)
        }
    }

    pub(super) fn play(&self, output: &mut dyn ClipOutput) -> Result<Option<u8>> {
        if self.once {
            output
                .play_once(self.frames)
                .map_err(crate::playback::OutputFailure)?;
            Ok(None)
        } else {
            Ok(output
                .play_timed_clip(self.frames)
                .map_err(crate::playback::OutputFailure)?)
        }
    }
}

#[derive(Default)]
pub(super) struct LiveRhythm(Option<(PanelProgram, Instant)>);

impl LiveRhythm {
    pub(super) fn start(&mut self, live: bool, program: Option<PanelProgram>) {
        self.0 = program
            .filter(|p| live && matches!(p, PanelProgram::Rhythm { .. }))
            .map(|p| (p, Instant::now()));
    }

    pub(super) fn changed(
        &mut self,
        wall: &pixel_outputs::Wall,
        scene: &pixel_core::PreparedScene,
    ) -> Option<PanelProgram> {
        let (last, time) = self.0.as_mut()?;
        if time.elapsed() < Duration::from_millis(80) {
            return None;
        }
        let next = wall.panel_program(scene)?;
        if *last == next || !matches!(next, PanelProgram::Rhythm { .. }) {
            return None;
        }
        *last = next;
        *time = Instant::now();
        Some(next)
    }
}

impl Shared {
    pub(super) fn wait_for_slot(
        &self,
        id: u64,
        timing: pixel_outputs::SlotClock,
        valid: impl Fn(&super::State) -> bool,
    ) -> bool {
        let pixel_outputs::SlotClock::Starting { at } = timing else {
            return false;
        };
        let mut state = self.state.lock().unwrap();
        if state.cancelled(id) {
            return false;
        }
        state.snapshot.starting_slot = true;
        let (mut state, _) = self
            .wake
            .wait_timeout_while(state, at.saturating_duration_since(Instant::now()), |s| {
                !s.cancelled(id) && !s.blank && valid(s)
            })
            .unwrap();
        let interrupted = !state.cancelled(id) && state.has_events() && Instant::now() < at;
        if state.id == id && !interrupted {
            state.snapshot.starting_slot = false;
            state.snapshot.uploading = false;
        }
        interrupted
    }
}

impl Job {
    pub(super) fn recalled_clock(
        &self,
        timing: pixel_outputs::SlotClock,
    ) -> Result<pixel_outputs::SlotClock> {
        use pixel_outputs::SlotClock;
        if let SlotClock::Finishing { slot, started } = timing
            && let Some(index) = self
                .slots
                .as_ref()
                .and_then(|p| p.order().iter().position(|&n| n == slot))
        {
            let ms = self.project.sequence()?.items()[index].duration_ms;
            return Ok(SlotClock::Starting {
                at: started + Duration::from_millis(ms),
            });
        }
        Ok(timing)
    }

    pub(super) fn render_clips(
        &mut self,
        registry: &Registry,
        shared: &Shared,
        output: &mut dyn ClipOutput,
        touched: &mut bool,
    ) -> Result<()> {
        let mut current = None;
        let mut canvas = Canvas::default();
        let mut snapshot = Snapshot {
            playback_id: self.id,
            playing: true,
            native: true,
            size: self.wall.size(),
            frame: self.black.clone(),
            ..Snapshot::default()
        };
        self.prepare_slots(registry, shared, output, touched, &mut snapshot)?;
        let mut clock = Instant::now();
        let mut end_ms = 0;
        let mut live_frames = false;
        let mut last_frame = None;
        let mut rhythm = LiveRhythm::default();
        let mut restart_slot = false;
        let mut lead_in = None;
        let mut pending = None;
        'playback: loop {
            let (paused, skips, seek, align, events) = {
                let mut state = self.hold_blank(
                    shared,
                    &mut snapshot,
                    &mut EventOutput::Native(output, touched),
                )?;
                if state.cancelled(self.id) {
                    return Ok(());
                }
                (
                    state.paused,
                    std::mem::take(&mut state.skips),
                    state.seek.take(),
                    state.align.take(),
                    state.has_events(),
                )
            };
            if snapshot.blanked {
                lead_in = None;
            }
            let interrupted = snapshot.clear_event();
            // A saved loop can resume immediately at a cue boundary without uploading a partial GIF.
            let recall_held =
                std::mem::take(&mut restart_slot) && !paused && skips == 0 && seek.is_none();
            let align = align.filter(|_| {
                snapshot.slots_active && !interrupted && !paused && skips == 0 && seek.is_none()
            });
            if align.is_some_and(|(index, _)| index != snapshot.index) {
                snapshot.slot_pending = None;
            }
            let anchor = align.or(lead_in.take());
            if let Some((index, at)) = anchor {
                let offset = at.elapsed().as_millis() as u64;
                self.transport.seek(index, offset);
                clock = at + Duration::from_millis(offset);
                current = None;
            }
            let rebase = anchor.is_some();
            let delta = if interrupted || rebase {
                0
            } else {
                (clock.elapsed().as_millis() as u64).min(end_ms - snapshot.elapsed_ms)
            };
            clock += Duration::from_millis(delta);
            // Start the transfer before the autonomous list wraps back to its first slot.
            let handoff = snapshot.slots_active
                && !events
                && snapshot.slot_pending.is_none()
                && !snapshot.paused
                && !paused
                && !interrupted
                && !rebase
                && skips == 0
                && seek.is_none()
                && end_ms == snapshot.duration_ms
                && end_ms - snapshot.elapsed_ms - delta
                    <= output.slot_exit_lead_ms().min(end_ms / 4)
                && self.slots.as_ref().is_some_and(|plan| {
                    plan.exits_to_live(
                        snapshot.index,
                        self.transport
                            .current_sequence()
                            .is_some_and(|seq| seq.looped()),
                    )
                });
            let delta = if handoff {
                end_ms - snapshot.elapsed_ms
            } else {
                delta
            };
            let boundary = !rebase && !snapshot.paused && snapshot.elapsed_ms + delta >= end_ms;
            let return_cue = if interrupted && !paused && skips == 0 && seek.is_none() {
                snapshot.slot_pending.take()
            } else {
                None
            };
            if paused || skips != 0 || seek.is_some() {
                snapshot.slot_pending = None;
            }
            let sought = if let Some(index) = return_cue {
                self.transport.seek(index, 0)
            } else if recall_held {
                self.transport.seek(snapshot.index, 0)
            } else {
                seek.is_some_and(|(index, offset)| self.transport.seek(index, offset))
            };
            if boundary && let Some(target) = snapshot.slot_pending.take() {
                self.transport.seek(target, 0);
            } else if !sought {
                self.transport.advance(delta);
            }
            if paused {
                self.transport.pause()
            } else {
                self.transport.resume()
            }
            for _ in 0..skips {
                self.transport.next_cue();
            }
            let Some(pos) = self.transport.current() else {
                return self.finish_events(
                    registry,
                    shared,
                    &mut snapshot,
                    EventOutput::Native(output, touched),
                );
            };
            let changed = current.is_none()
                || skips > 0
                || pos.index != snapshot.index
                || (sought && self.project.playlist().transition.active())
                || (boundary && pos.elapsed_ms == 0);
            let control = skips > 0 || paused != snapshot.paused || sought;
            let stored_cue = self.slots.as_ref().is_some_and(|p| p.stored(pos.index));
            let transfer = interrupted
                || control
                || ((changed || boundary)
                    && !snapshot.can_align(pos.index)
                    && snapshot.slot_pending.is_none());
            if changed {
                let name = &self.project.scenes[pos.scene_id].name;
                current = Some(
                    self.project
                        .prepare_clip_at(
                            registry,
                            self.transport.current_sequence().unwrap(),
                            pos.index,
                            pos.elapsed_ms,
                        )
                        .with_context(|| name.clone())?,
                );
                snapshot.scene.clone_from(name);
                snapshot.index = pos.index;
            }
            if (changed || sought)
                && let Some(ms) = current.as_mut().unwrap().begin_cue()
            {
                self.transport.extend_current(ms);
            }
            let pos = self.transport.current().unwrap();
            snapshot.duration_ms = pos.duration_ms;
            if changed || interrupted {
                snapshot.set_sources(current.as_ref().unwrap());
            }
            let scene = current.as_ref().unwrap();
            snapshot.elapsed_ms = pos.elapsed_ms;
            snapshot.paused = paused;
            if changed || transfer {
                end_ms = (pos.elapsed_ms + 10_000).min(pos.duration_ms);
            }
            if transfer {
                snapshot.recalled_slot = None;
                snapshot.slots_active = false;
                snapshot.uploading = true;
                scene.render(pos.elapsed_ms, &mut canvas);
                pending = Some(super::PendingFrame {
                    name: snapshot.scene.clone(),
                    pixels: Arc::new(std::mem::take(&mut canvas.rgb)),
                });
                {
                    let mut state = shared.state.lock().unwrap();
                    if state.cancelled(self.id) {
                        return Ok(());
                    }
                    if state.skips == 0 && state.paused == paused && state.seek.is_none() {
                        state.align = None;
                        state.snapshot = snapshot.clone();
                        state.snapshot.pending_frame.clone_from(&pending);
                    }
                }
                let recall = self
                    .slots
                    .as_ref()
                    .filter(|_| stored_cue && !paused && pos.elapsed_ms == 0);
                let program = self.wall.panel_program(scene).filter(|p| {
                    !paused
                        && recall.is_none()
                        && output.supports_program(p)
                        && (pos.elapsed_ms == 0
                            || !matches!(p, pixel_outputs::PanelProgram::Stopwatch))
                });
                let text = if program.is_none()
                    && !paused
                    && pos.elapsed_ms == 0
                    && recall.is_none()
                    && output.supports_text()
                {
                    self.wall
                        .timed_text(scene, Some(pos.duration_ms))
                        .filter(|run| output.supports_text_run(run))
                } else {
                    None
                };
                let frames = if recall.is_some() || text.is_some() || program.is_some() {
                    Vec::new()
                } else if paused || scene.requires_live_input() || end_ms - pos.elapsed_ms < 10 {
                    scene.render(pos.elapsed_ms, &mut canvas);
                    let frame = self
                        .wall
                        .split(&canvas.rgb)
                        .map_err(anyhow::Error::msg)?
                        .remove(0);
                    vec![(frame, 1)]
                } else {
                    crate::sample_temporary(
                        scene,
                        &self.wall,
                        pos.elapsed_ms,
                        end_ms - pos.elapsed_ms,
                    )
                    .with_context(|| snapshot.scene.clone())?
                };
                let upload = Upload::new(scene, &frames);
                live_frames = !paused
                    && !frames.is_empty()
                    && (scene.requires_live_input() || !upload.fits(output));
                {
                    let state = shared.state.lock().unwrap();
                    if state.cancelled(self.id) {
                        return Ok(());
                    }
                    if state.blank
                        || state.skips != 0
                        || state.paused != paused
                        || state.seek.is_some()
                    {
                        current = None;
                        snapshot.slots_active = false;
                        clock = Instant::now();
                        continue;
                    }
                }
                *touched = true;
                snapshot.native_text = text.is_some();
                snapshot.native_program = program.is_some();
                snapshot.live_frames = live_frames;
                rhythm.start(scene.requires_live_input(), program);
                let mut timing = pixel_outputs::SlotClock::Accepted;
                if let Some(plan) = recall {
                    plan.start(output, pos.index)?;
                    snapshot.slot_head = pos.index;
                    snapshot.slots_confirmed = true;
                    timing = output.slot_clock();
                    if let pixel_outputs::SlotClock::Finishing { slot, started } = timing
                        && let Some(index) = plan.order().iter().position(|&n| n == slot)
                        && started.elapsed().as_millis()
                            < u128::from(self.project.sequence()?.items()[index].duration_ms)
                    {
                        snapshot.slot_pending = Some(pos.index);
                        snapshot.slots_active = true;
                        snapshot.uploading = false;
                        lead_in = Some((index, started));
                        continue;
                    }
                    let mut state = shared.state.lock().unwrap();
                    if state.id == self.id {
                        state.snapshot.slots_confirmed = true;
                        state.snapshot.slots_active = true;
                        state.snapshot.slot_head = pos.index;
                        state.snapshot.uploading =
                            matches!(timing, pixel_outputs::SlotClock::Starting { .. });
                        state.snapshot.starting_slot = state.snapshot.uploading;
                        state.snapshot.event = None;
                        state.snapshot.event_origin = None;
                    }
                } else if let Some(program) = program {
                    output
                        .send_program(&program)
                        .map_err(crate::playback::OutputFailure)
                        .context("Panel program")?;
                    end_ms = pos.duration_ms;
                    snapshot.sent += 1;
                } else if let Some(text) = text {
                    output
                        .send_text(&text)
                        .map_err(crate::playback::OutputFailure)
                        .context("Panel text")?;
                    end_ms = pos.duration_ms;
                    snapshot.sent += 1;
                } else if live_frames {
                    end_ms = pos.duration_ms;
                    let sent_at = Instant::now();
                    if handoff {
                        output.send_after_slots(&frames[0].0)
                    } else {
                        output.send(&frames[0].0)
                    }
                    .map_err(crate::playback::OutputFailure)?;
                    snapshot.record_frame(sent_at);
                    last_frame = Some(frames[0].0.clone());
                    snapshot.sent += 1;
                } else {
                    snapshot.recalled_slot = upload
                        .play(output)
                        .with_context(|| snapshot.scene.clone())?;
                    if snapshot.recalled_slot.is_some() {
                        timing = self.recalled_clock(output.slot_clock())?;
                    }
                    snapshot.sent += 1;
                }
                snapshot.slots_active = recall.is_some();
                while shared.wait_for_slot(self.id, timing, |s| {
                    s.skips == 0 && s.paused == paused && s.seek.is_none() && !s.has_events()
                }) {
                    let held = self.show_events(
                        registry,
                        shared,
                        &mut snapshot,
                        EventOutput::Native(output, touched),
                    )?;
                    if snapshot.event.is_some() || snapshot.blanked {
                        restart_slot = held;
                        continue 'playback;
                    }
                }
                // Exclude the transfer from cue time, including after a pause or seek.
                clock = Instant::now();
                snapshot.uploading = false;
            }
            let tick = Instant::now();
            if !transfer
                && !paused
                && let Some(program) = rhythm.changed(&self.wall, scene)
            {
                output
                    .send_program(&program)
                    .map_err(crate::playback::OutputFailure)
                    .context("Panel rhythm")?;
                snapshot.sent += 1;
            }
            let smooth = live_frames && scene.smooth_frames();
            if changed
                || transfer
                || (!paused && scene.animated() && (!smooth || output.transition_delay().is_zero()))
            {
                scene.render(pos.elapsed_ms, &mut canvas);
                if live_frames && !transfer && delta > 0 {
                    let frame = self
                        .wall
                        .split(&canvas.rgb)
                        .map_err(anyhow::Error::msg)?
                        .remove(0);
                    if last_frame.as_ref() != Some(&frame) {
                        let sent_at = Instant::now();
                        output
                            .send_live(
                                last_frame.as_ref().filter(|_| scene.smooth_frames()),
                                &frame,
                            )
                            .map_err(crate::playback::OutputFailure)?;
                        snapshot.record_frame(sent_at);
                        last_frame = Some(frame);
                        snapshot.sent += 1;
                    }
                }
                snapshot.frame = Arc::new(std::mem::take(&mut canvas.rgb));
            }
            let mut state = shared.state.lock().unwrap();
            if state.id == self.id {
                state.snapshot.sent = snapshot.sent;
            }
            if state.cancelled(self.id) {
                return Ok(());
            }
            if !state.blank && state.skips == 0 && state.paused == paused && state.seek.is_none() {
                state.snapshot = snapshot.clone();
                if snapshot.slot_pending.is_some() {
                    state.snapshot.pending_frame.clone_from(&pending);
                } else {
                    pending = None;
                }
                if (!paused && state.has_events())
                    || !state.schedule.is_empty()
                    || state.live.is_some()
                {
                    drop(state);
                    let stored = stored_cue || snapshot.recalled_slot.is_some();
                    let held = self.show_events(
                        registry,
                        shared,
                        &mut snapshot,
                        EventOutput::Native(output, touched),
                    )?;
                    restart_slot = stored && held;
                } else if paused {
                    drop(shared.wake.wait(state).unwrap());
                } else {
                    let interval = (end_ms - pos.elapsed_ms).min(50);
                    let mut wait = Duration::from_millis(interval).saturating_sub(tick.elapsed());
                    if smooth {
                        wait = wait
                            .max(output.transition_delay())
                            .min(Duration::from_millis(end_ms - pos.elapsed_ms));
                    }
                    if !wait.is_zero() {
                        drop(shared.wake.wait_timeout(state, wait).unwrap());
                    }
                }
            }
        }
    }
}
