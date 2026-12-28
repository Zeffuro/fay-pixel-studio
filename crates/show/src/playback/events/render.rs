mod preload;
mod transition;
use super::Decision;
use super::{EventOutput, Pending, Resume, Scheduled, SequenceEnd};
use crate::playback::{Job, Shared, Snapshot, State, clips::LiveRhythm, collect_status};
use anyhow::{Context, Result};
use pixel_core::{Canvas, Registry, Scene};
use std::sync::{Arc, Weak, atomic::Ordering};
use std::time::{Duration, Instant};

enum Showing {
    Timed(Box<Pending>, u64, u64),
    Scheduled(Arc<Scheduled>),
    Live(Arc<Scene>),
}

fn offset<T>(saved: &Option<(Weak<T>, Duration)>, item: &Arc<T>) -> Duration {
    saved
        .as_ref()
        .filter(|(old, _)| old.as_ptr() == Arc::as_ptr(item))
        .map_or(Duration::ZERO, |(_, elapsed)| *elapsed)
}

impl State {
    fn owns_cue(&self, cue: &Arc<Scheduled>) -> bool {
        self.schedule
            .front()
            .is_some_and(|(next, _)| Arc::ptr_eq(next, cue))
    }
}

impl Job {
    pub(in crate::playback) fn finish_events(
        &self,
        registry: &Registry,
        shared: &Shared,
        snapshot: &mut Snapshot,
        output: EventOutput<'_>,
    ) -> Result<()> {
        let mut state = shared.state.lock().unwrap();
        if state.cancelled(self.id) {
            return Ok(());
        }
        // Close admission atomically with draining cues accepted at the playlist boundary.
        state.standalone = true;
        drop(state);
        self.show_events(registry, shared, snapshot, output)?;
        if let Some(error) = snapshot.error.take() {
            anyhow::bail!(error);
        }
        Ok(())
    }

    pub(in crate::playback) fn show_events(
        &self,
        registry: &Registry,
        shared: &Shared,
        snapshot: &mut Snapshot,
        mut output: EventOutput<'_>,
    ) -> Result<bool> {
        let mut recall = false;
        let mut canvas = Canvas::default();
        let mut scheduled_position = None;
        let mut live_position = None;
        let mut displayed_cue = Weak::new();
        loop {
            let mut transition = pixel_core::Transition::default();
            let showing = {
                let mut state = self.hold_blank(shared, snapshot, &mut output)?;
                if !state.can_show(self.id) {
                    return Ok(recall);
                }
                state.expire_events();
                let protected = state.schedule.front().is_some_and(|(cue, _)| cue.protect);
                if !protected && let Some(next) = state.next_event() {
                    let source_generation = next.source.load(Ordering::Relaxed);
                    Showing::Timed(Box::new(next), state.event_generation, source_generation)
                } else if let Some((cue, _)) = state.schedule.front() {
                    Showing::Scheduled(cue.clone())
                } else if let Some(scene) = &state.live {
                    let scene = scene.clone();
                    let requested = std::mem::take(&mut state.live_transition);
                    if !snapshot.blanked && (snapshot.event.is_none() || snapshot.live_scene) {
                        transition = requested;
                    }
                    Showing::Live(scene)
                } else {
                    return Ok(recall);
                }
            };
            let valid = |state: &State| {
                state.can_schedule(self.id)
                    && match &showing {
                        Showing::Timed(p, generation, source_generation) => {
                            state.event_generation == *generation
                                && p.source.load(Ordering::Relaxed) == *source_generation
                        }
                        Showing::Scheduled(cue) => {
                            state.owns_cue(cue)
                                && (cue.protect || !state.events.iter().any(Pending::ready))
                        }
                        Showing::Live(scene) => {
                            state.owns_live(scene)
                                && state.schedule.is_empty()
                                && !state.events.iter().any(Pending::ready)
                        }
                    }
            };
            if let Showing::Scheduled(cue) = &showing
                && let EventOutput::Native(..) = output
            {
                self.preload_calendar(registry, shared, snapshot, &mut output, cue, valid)?;
                if !valid(&shared.state.lock().unwrap()) {
                    continue;
                }
            }
            let (source, duration_ms, slot, position) = match &showing {
                Showing::Timed(p, ..) => (
                    &p.event.scene,
                    Some(p.event.duration_ms),
                    p.event.slot,
                    Duration::ZERO,
                ),
                Showing::Scheduled(cue) => (
                    &cue.scene,
                    Some(cue.duration_ms),
                    None,
                    offset(&scheduled_position, cue),
                ),
                Showing::Live(scene) => (scene.as_ref(), None, None, offset(&live_position, scene)),
            };
            let clock = match &showing {
                Showing::Scheduled(cue) => cue.start(),
                _ => None,
            };
            let elapsed_at =
                |fallback| clock.map_or(fallback, |start| start.elapsed().unwrap_or_default());
            let position = elapsed_at(position);
            if duration_ms.is_some_and(|ms| position >= Duration::from_millis(ms)) {
                if let Showing::Scheduled(cue) = &showing {
                    let mut state = shared.state.lock().unwrap();
                    if state.owns_cue(cue) {
                        state.schedule.pop_front();
                    }
                }
                continue;
            }
            let start_ms = position.as_millis() as u64;
            let slot = slot.filter(|s| snapshot.event_slots.contains(s));
            let prepared = (|| -> Result<_> {
                let scene = source.prepare(registry, self.wall.size())?;
                let program = match &output {
                    EventOutput::Native(panel, _) if clock.is_none() && slot.is_none() => {
                        self.wall.panel_program(&scene).filter(|p| {
                            panel.supports_program(p)
                                && (start_ms == 0
                                    || !matches!(p, pixel_outputs::PanelProgram::Stopwatch))
                        })
                    }
                    _ => None,
                };
                let text = match &output {
                    EventOutput::Native(panel, _)
                        if clock.is_none()
                            && start_ms == 0
                            && slot.is_none()
                            && program.is_none()
                            && panel.supports_text() =>
                    {
                        self.wall
                            .timed_text(&scene, duration_ms)
                            .filter(|run| panel.supports_text_run(run))
                    }
                    _ => None,
                };
                let clip = if matches!(output, EventOutput::Native(..))
                    && slot.is_none()
                    && text.is_none()
                    && program.is_none()
                    && !scene.requires_live_input()
                {
                    if clock.is_some() {
                        preload::calendar_clip(&scene, &self.wall, start_ms, duration_ms)
                    } else {
                        match duration_ms.map(|ms| ms.saturating_sub(start_ms)) {
                            Some(ms @ 10..=10_000) => {
                                crate::sample_temporary(&scene, &self.wall, start_ms, ms)?
                            }
                            None if let Some(ms @ 10..=10_000) = scene.loop_duration_ms() => {
                                crate::sample_from(&scene, &self.wall, start_ms, ms)
                                    .unwrap_or_default()
                            }
                            _ => Vec::new(),
                        }
                    }
                } else {
                    Vec::new()
                };
                Ok((scene, clip, text, program))
            })();
            let (scene, clip, text, program) = match prepared {
                Ok(pair) => pair,
                Err(error) => {
                    let mut state = shared.state.lock().unwrap();
                    if !valid(&state) {
                        continue;
                    }
                    if let Showing::Timed(p, ..) = &showing {
                        p.record(Decision::Failed);
                    }
                    snapshot.error = Some(format!("{}: {error:#}", source.name));
                    if let Showing::Scheduled(cue) = &showing {
                        state.schedule.pop_front();
                        if cue.batch.is_some() {
                            while state
                                .schedule
                                .front()
                                .is_some_and(|(next, _)| next.same_batch(cue))
                            {
                                state.schedule.pop_front();
                            }
                        }
                    }
                    if let Showing::Live(_) = &showing {
                        if state.standalone {
                            return Err(error).with_context(|| source.name.clone());
                        }
                        state.live = None;
                    }
                    continue;
                }
            };
            let duration = duration_ms.map_or(Duration::MAX, Duration::from_millis);
            let upload = crate::playback::clips::Upload::new(&scene, &clip);
            let render_live = slot.is_none()
                && text.is_none()
                && program.is_none()
                && matches!(&output, EventOutput::Native(panel, _)
                    if clip.is_empty() || !upload.fits(&**panel));
            let animated = scene.animated();
            let mut rhythm = LiveRhythm::default();
            rhythm.start(scene.requires_live_input(), program);
            let mut start = Instant::now();
            let mut first = true;
            let mut last_frame = None;
            let mut from = transition.active().then(|| snapshot.frame.clone());
            let blend_time = Duration::from_millis(transition.duration_ms.min(10_000));
            loop {
                // Blend into frame zero, then start normal playback, including native programs.
                let age = start.elapsed();
                if from.is_some() && age >= blend_time {
                    from = None;
                    first = true;
                    last_frame = None;
                }
                let blending = from.is_some();
                let live = render_live || (blending && matches!(output, EventOutput::Native(..)));
                let elapsed = elapsed_at(if first || blending {
                    position
                } else {
                    position + age
                });
                if elapsed >= duration {
                    break;
                }
                if !first
                    && live
                    && !blending
                    && scene.smooth_frames()
                    && let EventOutput::Native(panel, _) = &output
                {
                    let delay = panel.transition_delay().min(duration - elapsed);
                    if !delay.is_zero() {
                        let state = shared.state.lock().unwrap();
                        if !valid(&state) {
                            break;
                        }
                        drop(shared.wake.wait_timeout(state, delay).unwrap());
                        continue;
                    }
                }
                let mut frames = Vec::new();
                let frame = if first || animated || blending {
                    scene.render(elapsed.as_millis() as u64, &mut canvas);
                    if let Some(previous) = &from {
                        transition.apply(
                            age.as_millis() as u64,
                            self.wall.size().0,
                            previous,
                            &mut canvas.rgb,
                        );
                    }
                    if live
                        || matches!(&output, EventOutput::Stream(outputs) if !outputs.is_empty())
                    {
                        frames = self.wall.split(&canvas.rgb).map_err(anyhow::Error::msg)?;
                    }
                    Some(Arc::new(std::mem::take(&mut canvas.rgb)))
                } else {
                    None
                };
                let mut state = shared.state.lock().unwrap();
                if !valid(&state) {
                    break;
                }
                if first && let Showing::Timed(p, ..) = &showing {
                    if p.queued.elapsed() >= p.lifetime {
                        p.record(Decision::Expired);
                        state.events.retain(|p| p.priority != u8::MAX);
                        break;
                    }
                    state.release_report();
                    for step in state
                        .events
                        .iter_mut()
                        .take_while(|step| step.priority == u8::MAX)
                    {
                        step.lifetime = Duration::MAX;
                    }
                }
                if let Some(frame) = frame {
                    snapshot.frame = frame;
                }
                snapshot.event_elapsed_ms = elapsed.as_millis() as u64;
                if first {
                    snapshot.event = Some(source.name.clone());
                    snapshot.event_origin = match &showing {
                        Showing::Timed(p, ..) => p.origin(),
                        _ => None,
                    };
                    snapshot.blanked = false;
                    snapshot.paused = false;
                    snapshot.event_duration_ms = duration_ms.unwrap_or_default();
                    snapshot.scheduled = matches!(&showing, Showing::Scheduled(_));
                    if let Showing::Scheduled(cue) = &showing
                        && displayed_cue.as_ptr() != Arc::as_ptr(cue)
                    {
                        displayed_cue = Arc::downgrade(cue);
                        snapshot.schedule_cue += 1;
                    }
                    snapshot.set_sources(&scene);
                    snapshot.live_scene = duration_ms.is_none();
                    if snapshot.live_scene {
                        recall = state.resume == Resume::RecallSlot;
                    }
                    snapshot.slots_active = false;
                    snapshot.recalled_slot = None;
                    snapshot.native_text = !blending && text.is_some();
                    snapshot.native_program = !blending && program.is_some();
                    snapshot.live_frames = live;
                }
                if state.standalone && snapshot.live_scene {
                    snapshot.scene.clone_from(&source.name);
                    snapshot.elapsed_ms = elapsed.as_millis() as u64;
                }
                let update = if first || blending {
                    None
                } else {
                    rhythm.changed(&self.wall, &scene)
                };
                let changed = live && !frames.is_empty() && last_frame.as_ref() != frames.first();
                if !(first && blending)
                    && (first || update.is_some() || changed)
                    && let EventOutput::Native(panel, touched) = &mut output
                {
                    **touched = true;
                    snapshot.uploading = first;
                    let previous = state.snapshot.frame.clone();
                    state.align = None;
                    state.snapshot = snapshot.clone();
                    state.snapshot.frame = previous;
                    if first {
                        state.snapshot.pending_frame = Some(crate::playback::PendingFrame {
                            name: source.name.clone(),
                            pixels: snapshot.frame.clone(),
                        });
                    }
                    drop(state);
                    let sent = (|| -> Result<()> {
                        if let Some(slot) = slot {
                            panel
                                .play_slots(&[slot])
                                .map_err(crate::playback::OutputFailure)
                                .context("Event recall")?;
                            snapshot.recalled_slot = Some(slot);
                        } else if !blending
                            && let Some(program) = update.as_ref().or(program.as_ref())
                        {
                            panel
                                .send_program(program)
                                .map_err(crate::playback::OutputFailure)
                                .context("Panel program")?;
                            snapshot.sent += 1;
                        } else if live {
                            let sent_at = Instant::now();
                            panel
                                .send_live(
                                    last_frame
                                        .as_ref()
                                        .filter(|_| !blending && scene.smooth_frames()),
                                    &frames[0],
                                )
                                .map_err(crate::playback::OutputFailure)
                                .context("Event frame")?;
                            snapshot.record_frame(sent_at);
                            last_frame = frames.pop();
                            snapshot.sent += 1;
                        } else if let Some(text) = &text {
                            panel
                                .send_text(text)
                                .map_err(crate::playback::OutputFailure)
                                .context("Panel text")?;
                            snapshot.sent += 1;
                        } else {
                            snapshot.recalled_slot =
                                upload.play(*panel).context("Event playback")?;
                            snapshot.sent += 1;
                        }
                        if first && (slot.is_some() || snapshot.recalled_slot.is_some()) {
                            shared.wait_for_slot(
                                self.id,
                                self.recalled_clock(panel.slot_clock())?,
                                valid,
                            );
                        }
                        Ok(())
                    })();
                    if sent.is_err()
                        && first
                        && let Showing::Timed(p, ..) = &showing
                    {
                        p.record(Decision::Failed);
                    }
                    sent?;
                    snapshot.uploading = false;
                    state = shared.state.lock().unwrap();
                    if state.id == self.id {
                        state.snapshot.sent = snapshot.sent;
                        if live {
                            // A newer edit can supersede this scene during a successful frame write.
                            state.snapshot.frame.clone_from(&snapshot.frame);
                            state.snapshot.pending_frame = None;
                        }
                    }
                    if !valid(&state) {
                        break;
                    }
                }
                if first && !blending {
                    start = Instant::now();
                }
                if let EventOutput::Stream(outputs) = &output {
                    for (route, frame) in outputs.iter().zip(frames) {
                        if first {
                            route.invalidate();
                        }
                        if let Err(error) =
                            route.offer_live(frame, !blending && scene.smooth_frames())
                        {
                            snapshot.error.get_or_insert(error);
                        }
                    }
                    collect_status(snapshot, outputs);
                }
                state.snapshot = snapshot.clone();
                if first && let Showing::Timed(p, ..) = &showing {
                    p.record(Decision::Started);
                }
                first = false;
                let remaining = duration.saturating_sub(elapsed_at(position + start.elapsed()));
                let wait = if animated || duration_ms.is_none() || snapshot.scheduled {
                    remaining.min(Duration::from_millis(50))
                } else if matches!(output, EventOutput::Stream(_))
                    && snapshot.routes.iter().any(|r| r.busy || r.pending)
                {
                    remaining.min(Duration::from_millis(100))
                } else {
                    remaining
                };
                let wait = if blending {
                    (blend_time / 2)
                        .min(Duration::from_millis(50))
                        .min(blend_time.saturating_sub(start.elapsed()))
                } else if live
                    && scene.smooth_frames()
                    && let EventOutput::Native(panel, _) = &output
                {
                    wait.max(panel.transition_delay()).min(remaining)
                } else {
                    wait
                };
                drop(shared.wake.wait_timeout(state, wait).unwrap());
            }
            let elapsed = elapsed_at(if first || from.is_some() {
                position
            } else {
                position + start.elapsed()
            });
            if !first && elapsed >= duration && !matches!(showing, Showing::Live(_)) {
                self.finish_sequence(shared, snapshot, &mut output, &showing)?;
            }
            match &showing {
                Showing::Scheduled(cue) if elapsed >= duration => {
                    let mut state = shared.state.lock().unwrap();
                    if state.owns_cue(cue) {
                        state.schedule.pop_front();
                    }
                }
                Showing::Scheduled(cue) => {
                    if cue.batch.is_none() {
                        scheduled_position = Some((Arc::downgrade(cue), elapsed))
                    }
                }
                Showing::Live(scene) => live_position = Some((Arc::downgrade(scene), elapsed)),
                Showing::Timed(..) => {}
            }
        }
    }
}
