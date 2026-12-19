use super::*;
use crate::playback::PendingFrame;

const BLACK: Duration = Duration::from_millis(420);
const DRAIN_LIMIT: Duration = Duration::from_millis(2500);

impl Job {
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
        let frames = self.wall.split(&self.black).map_err(anyhow::Error::msg)?;
        let start = Instant::now();
        snapshot.native_program = false;
        snapshot.native_text = false;
        snapshot.recalled_slot = None;
        snapshot.live_frames = matches!(output, EventOutput::Native(..));
        snapshot.source_kinds = Arc::default();
        snapshot.event_elapsed_ms = snapshot.event_duration_ms;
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
                    .map_err(anyhow::Error::msg)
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
                    if let Err(message) = route.offer(frame) {
                        snapshot.error.get_or_insert(message);
                    }
                }
            }
        }
        snapshot.frame.clone_from(&self.black);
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
}
