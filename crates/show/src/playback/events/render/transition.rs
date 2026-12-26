use super::*;
use crate::playback::PendingFrame;
use std::sync::MutexGuard;

const BLACK: Duration = Duration::from_millis(420);
const DRAIN_LIMIT: Duration = Duration::from_millis(2500);

impl Job {
    pub(in crate::playback) fn hold_blank<'a>(
        &self,
        shared: &'a Shared,
        snapshot: &mut Snapshot,
        output: &mut EventOutput<'_>,
    ) -> Result<MutexGuard<'a, State>> {
        let mut state = shared.state.lock().unwrap();
        if !state.blank || state.cancelled(self.id) {
            return Ok(state);
        }
        snapshot.clear_event();
        snapshot.slots_active = false;
        snapshot.starting_slot = false;
        snapshot.uploading = false;
        let routes = match output {
            EventOutput::Stream(routes) => *routes,
            EventOutput::Native(..) => &[],
        };
        let mut before = Vec::with_capacity(routes.len());
        state = self.send_black(shared, state, snapshot, output, Some(&mut before))?;
        while state.blank && !state.cancelled(self.id) {
            if state.standalone
                && !self.idle_alert
                && state.live.is_none()
                && state.schedule.is_empty()
            {
                break;
            }
            let mut ready = true;
            for (route, previous) in routes.iter().zip(&before) {
                let status = route.status();
                if status.stopped || status.failed > previous.failed {
                    state.snapshot.blanked = false;
                    anyhow::bail!(
                        "Display clear not confirmed: {}",
                        status.last_error.as_deref().unwrap_or("Output stopped")
                    );
                }
                // Invalidation leaves only the in-flight write ahead of black. Later refreshes can overlap.
                ready &= status.sent > previous.sent.saturating_add(u64::from(previous.busy));
            }
            if !routes.is_empty() {
                collect_status(snapshot, routes);
            }
            if ready {
                snapshot.blanked = true;
                if std::mem::take(&mut state.resume_after_blank) {
                    state.blank = false;
                    break;
                }
                state.snapshot = snapshot.clone();
            }
            if routes.is_empty() {
                state = shared.wake.wait(state).unwrap();
            } else {
                let poll = if snapshot.blanked { 100 } else { 10 };
                state = shared
                    .wake
                    .wait_timeout(state, Duration::from_millis(poll))
                    .unwrap()
                    .0;
            }
        }
        Ok(state)
    }

    pub(super) fn finish_sequence(
        &self,
        shared: &Shared,
        snapshot: &mut Snapshot,
        output: &mut EventOutput<'_>,
        showing: &Showing,
    ) -> Result<()> {
        let owns_end = |state: &State| {
            state.can_schedule(self.id)
                && match showing {
                    Showing::Scheduled(cue) => {
                        state.owns_cue(cue)
                            && state
                                .schedule
                                .front()
                                .is_some_and(|(_, end)| *end == SequenceEnd::Black)
                    }
                    Showing::Timed(p, generation, source) => {
                        p.end == SequenceEnd::Black
                            && state.event_generation == *generation
                            && p.source.load(Ordering::Relaxed) == *source
                    }
                    Showing::Live(_) => false,
                }
        };
        let mut state = shared.state.lock().unwrap();
        if !owns_end(&state) {
            return Ok(());
        }
        let start = Instant::now();
        snapshot.event_elapsed_ms = snapshot.event_duration_ms;
        state = self.send_black(shared, state, snapshot, output, None)?;
        // Keep the boundary atomic with respect to queued alerts. Stop and replacement still win.
        while owns_end(&state) {
            let draining = if let EventOutput::Stream(routes) = output {
                collect_status(snapshot, routes);
                routes.iter().any(|route| {
                    let status = route.status();
                    status.busy || status.pending
                })
            } else {
                false
            };
            state.snapshot = snapshot.clone();
            let elapsed = start.elapsed();
            if elapsed >= BLACK && (!draining || elapsed >= DRAIN_LIMIT) {
                break;
            }
            let wait = if elapsed < BLACK {
                BLACK - elapsed
            } else {
                Duration::from_millis(20).min(DRAIN_LIMIT - elapsed)
            };
            state = shared.wake.wait_timeout(state, wait).unwrap().0;
        }
        Ok(())
    }

    fn send_black<'a>(
        &self,
        shared: &'a Shared,
        mut state: MutexGuard<'a, State>,
        snapshot: &mut Snapshot,
        output: &mut EventOutput<'_>,
        mut before: Option<&mut Vec<pixel_outputs::Status>>,
    ) -> Result<MutexGuard<'a, State>> {
        let frames = self.wall.split(&self.black).map_err(anyhow::Error::msg)?;
        snapshot.native_program = false;
        snapshot.native_text = false;
        snapshot.recalled_slot = None;
        snapshot.live_frames = matches!(output, EventOutput::Native(..));
        snapshot.source_kinds = Arc::default();
        match output {
            EventOutput::Native(panel, touched) => {
                **touched = true;
                state.snapshot.uploading = true;
                state.snapshot.pending_frame = Some(PendingFrame {
                    name: snapshot.event.clone().unwrap_or_default(),
                    pixels: self.black.clone(),
                });
                drop(state);
                panel
                    .send(&frames[0])
                    .map_err(crate::playback::OutputFailure)
                    .context("Sequence clear")?;
                snapshot.sent += 1;
                state = shared.state.lock().unwrap();
                if state.id == self.id {
                    state.snapshot.sent = snapshot.sent;
                    state.snapshot.uploading = false;
                    state.snapshot.pending_frame = None;
                    state.snapshot.frame.clone_from(&self.black);
                }
            }
            EventOutput::Stream(routes) => {
                for (route, frame) in routes.iter().zip(frames) {
                    route.invalidate();
                    if let Some(before) = &mut before {
                        before.push(route.status());
                    }
                    if let Err(message) = route.offer(frame) {
                        if before.is_some() {
                            anyhow::bail!("Display clear not confirmed: {message}");
                        }
                        snapshot.error.get_or_insert(message);
                    }
                }
            }
        }
        snapshot.frame.clone_from(&self.black);
        Ok(state)
    }
}
