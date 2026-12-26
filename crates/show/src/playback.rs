use crate::Project;
use anyhow::{Result, ensure};
use pixel_core::{Canvas, Registry, Scene};
use pixel_outputs::{ClipOutput, Dispatcher, Output, Wall};
mod clips;
mod events;
pub mod history;
mod storage;
pub use events::{
    EnqueueResult, IdleAlert, Interrupt, InterruptSender, LiveScene, Resume, SequenceEnd,
};
use events::{EventOutput, Pending};
pub use events::{MAX_REPORT_CARDS, MAX_REPORT_MS};
use pixel_timeline::Transport;
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
pub use storage::SlotPlan;

#[derive(Debug)]
struct OutputFailure(String);

impl std::fmt::Display for OutputFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OutputFailure {}

#[derive(Clone, Debug, Default)]
pub struct PendingFrame {
    pub name: String,
    pub pixels: Arc<Vec<[u8; 3]>>,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub playback_id: u64,
    pub event: Option<String>,
    pub event_origin: Option<history::Origin>,
    pub queued_alerts: usize,
    pub interrupted_schedule: Option<String>,
    pub event_elapsed_ms: u64,
    pub event_duration_ms: u64,
    pub scheduled: bool,
    pub schedule_pending: usize,
    pub schedule_standalone: bool,
    pub schedule_cue: u64,
    pub live_scene: bool,
    pub event_slots: Vec<u8>,
    pub scene: String,
    pub source_kinds: Arc<Vec<String>>,
    pub playlist_kinds: Arc<Vec<String>>,
    pub index: usize,
    pub elapsed_ms: u64,
    pub duration_ms: u64,
    pub paused: bool,
    pub blanked: bool,
    pub playing: bool,
    pub error: Option<String>,
    pub output_failed: bool,
    pub suspension_requested: bool,
    pub size: (u32, u32),
    pub frame: Arc<Vec<[u8; 3]>>,
    pub pending_frame: Option<PendingFrame>,
    pub sent: u64,
    pub routes: Vec<pixel_outputs::Status>,
    pub uploading: bool,
    pub native: bool,
    pub native_text: bool,
    pub native_program: bool,
    pub live_frames: bool,
    pub slot_count: usize,
    pub slot_writes: usize,
    pub slot_order: Vec<u8>,
    pub slot_head: usize,
    pub slots_active: bool,
    pub starting_slot: bool,
    pub slot_pending: Option<usize>,
    pub recalled_slot: Option<u8>,
    pub slots_confirmed: bool,
}

impl Snapshot {
    fn record_frame(&mut self, start: Instant) {
        if self.routes.is_empty() {
            self.routes.push(Default::default());
        }
        self.routes[0].record_frame(start, Instant::now());
    }

    fn clear_event(&mut self) -> bool {
        self.event_origin = None;
        self.live_scene = false;
        self.scheduled = false;
        self.event_elapsed_ms = 0;
        self.event_duration_ms = 0;
        let blanked = std::mem::take(&mut self.blanked);
        self.event.take().is_some() || blanked
    }

    pub fn can_align(&self, index: usize) -> bool {
        let n = self.slot_order.len();
        self.slots_active
            && index < n
            && self.slot_head < n
            && storage::run(&self.slot_order, self.slot_head).any(|i| i == index)
    }

    fn set_sources(&mut self, scene: &pixel_core::PreparedScene) {
        self.source_kinds = Arc::new(scene.contributing_kinds().map(str::to_owned).collect());
    }
}

fn visible_kinds(scene: &Scene) -> impl Iterator<Item = &str> {
    scene.visible_kinds()
}

enum Start {
    Playlist,
    At(usize, u64),
    Scene(Arc<Scene>),
    Schedule(Vec<Interrupt>),
    Alert(IdleAlert),
}

struct Job {
    id: u64,
    idle_alert: bool,
    project: Project,
    wall: Wall,
    transport: Transport,
    outputs: Vec<Box<dyn Output>>,
    clips: Option<Box<dyn ClipOutput>>,
    slots: Option<SlotPlan>,
    black: Arc<Vec<[u8; 3]>>,
}

#[derive(Default)]
struct State {
    playlist_kinds: Arc<Vec<String>>,
    queue: VecDeque<Job>,
    events: VecDeque<Pending>,
    schedule: VecDeque<(Arc<Interrupt>, SequenceEnd)>,
    live: Option<Arc<Scene>>,
    live_transition: pixel_core::Transition,
    resume: Resume,
    standalone: bool,
    event_generation: u64,
    id: u64,
    paused: bool,
    blank: bool,
    resume_after_blank: bool,
    skips: usize,
    seek: Option<(usize, u64)>,
    align: Option<(usize, Instant)>,
    stopped: bool,
    closing: bool,
    keep_slots: bool,
    snapshot: Snapshot,
}

impl State {
    fn status(&self) -> Snapshot {
        Snapshot {
            queued_alerts: self
                .events
                .iter()
                .filter(|item| item.starts_alert())
                .count(),
            interrupted_schedule: if self.snapshot.event.is_some()
                && !self.snapshot.scheduled
                && !self.snapshot.live_scene
            {
                self.schedule.front().map(|(cue, _)| cue.scene.name.clone())
            } else {
                None
            },
            playlist_kinds: self.playlist_kinds.clone(),
            suspension_requested: self.blank || self.paused,
            schedule_pending: self.schedule.len(),
            schedule_standalone: self.standalone
                && self.live.is_none()
                && !self.schedule.is_empty(),
            ..self.snapshot.clone()
        }
    }

    fn cancelled(&self, id: u64) -> bool {
        self.closing || self.stopped || self.id != id
    }
}

#[derive(Default)]
struct Shared {
    history: history::History,
    state: Mutex<State>,
    wake: Condvar,
}

pub struct Playback {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Playback {
    pub fn history(&self) -> history::History {
        self.shared.history.clone()
    }
    pub fn new(registry: Arc<Registry>) -> Self {
        let shared = Arc::new(Shared::default());
        let receiver = shared.clone();
        let worker = thread::Builder::new()
            .name("playback".into())
            .spawn(move || {
                loop {
                    let mut state = receiver.state.lock().unwrap();
                    while state.queue.is_empty() && !state.closing {
                        state = receiver.wake.wait(state).unwrap();
                    }
                    let Some(job) = state.queue.pop_front() else {
                        break;
                    };
                    drop(state);
                    job.run(&registry, &receiver);
                }
            });
        if let Err(error) = &worker {
            shared.state.lock().unwrap().snapshot.error = Some(error.to_string());
        }
        Self {
            shared,
            worker: worker.ok(),
        }
    }

    /// Pass one output per panel in wall.panels() slot order, or none for preview.
    pub fn play(&self, project: Project, outputs: Vec<Box<dyn Output>>) -> Result<()> {
        self.enqueue(project, outputs, None, Start::Playlist, None)
    }

    pub fn preview_at(&self, project: Project, index: usize, offset_ms: u64) -> Result<()> {
        self.enqueue(project, vec![], None, Start::At(index, offset_ms), None)
    }

    pub fn play_clips(&self, project: Project, output: Box<dyn ClipOutput>) -> Result<()> {
        self.enqueue(project, vec![], Some(output), Start::Playlist, None)
    }

    pub fn play_slots(
        &self,
        project: Project,
        output: Box<dyn ClipOutput>,
        plan: SlotPlan,
    ) -> Result<()> {
        plan.check(&project)?;
        self.enqueue(project, vec![], Some(output), Start::Playlist, Some(plan))
    }

    fn enqueue(
        &self,
        project: Project,
        outputs: Vec<Box<dyn Output>>,
        clips: Option<Box<dyn ClipOutput>>,
        start: Start,
        slots: Option<SlotPlan>,
    ) -> Result<()> {
        ensure!(
            self.worker
                .as_ref()
                .is_some_and(|worker| !worker.is_finished()),
            "Playback unavailable"
        );
        ensure!(
            clips.is_none() || project.panels.len() == 1,
            "Native clips require one display"
        );
        let wall = project.wall()?;
        ensure!(
            outputs.is_empty() || outputs.len() == wall.panels().len(),
            "Output count does not match wall"
        );
        let mut transport = Transport::default();
        let mut live = None;
        let mut schedule = VecDeque::new();
        let mut idle = None;
        let mut playlist_kinds = std::collections::BTreeSet::new();
        match start {
            Start::Scene(scene) => live = Some(scene),
            Start::Schedule(cues) => {
                schedule = cues
                    .into_iter()
                    .map(|cue| (Arc::new(cue), SequenceEnd::Direct))
                    .collect()
            }
            Start::Alert(batch) => idle = Some(batch),
            Start::Playlist | Start::At(..) => {
                let sequence = project.sequence()?;
                ensure!(!sequence.items().is_empty(), "Empty playlist");
                let mut seen = std::collections::HashSet::new();
                for item in sequence.items() {
                    if seen.insert(&item.scene_id) {
                        playlist_kinds.extend(
                            project
                                .resolved_scene(&item.scene_id)?
                                .visible_kinds()
                                .map(str::to_owned),
                        );
                    }
                }
                transport.play(sequence);
                if let Start::At(index, offset) = start {
                    ensure!(transport.seek(index, offset), "Invalid timeline position");
                }
            }
        }
        let size = wall.size();
        let black = Arc::new(vec![[0; 3]; (size.0 * size.1) as usize]);
        let mut state = self.shared.state.lock().unwrap();
        let standalone = transport.current().is_none();
        ensure!(
            !standalone || !state.snapshot.playing,
            "Playback is already active"
        );
        ensure!(state.queue.len() < 2, "Playback is still switching");
        if let Some(batch) = &idle {
            ensure!(
                batch.valid_for(&self.shared, &state),
                "Alert cancelled or expired"
            );
        }
        state.id = state.id.wrapping_add(1);
        state.clear_events();
        let idle_alert = idle.is_some();
        if let Some(batch) = idle {
            state.events = batch.events;
        }
        state.standalone = standalone;
        state.schedule = schedule;
        state.live = live;
        let id = state.id;
        state.paused = false;
        state.blank = false;
        state.resume_after_blank = false;
        state.skips = 0;
        state.seek = None;
        state.align = None;
        state.stopped = false;
        state.playlist_kinds = Arc::new(playlist_kinds.into_iter().collect());
        state.snapshot = Snapshot {
            playback_id: id,
            size,
            frame: black.clone(),
            playing: true,
            native: clips.is_some(),
            uploading: slots.is_some(),
            ..Snapshot::default()
        };
        if let Some(plan) = &slots {
            plan.describe(&mut state.snapshot);
        }
        state.queue.push_back(Job {
            id,
            idle_alert,
            project,
            wall,
            transport,
            outputs,
            clips,
            slots,
            black,
        });
        self.shared.wake.notify_one();
        Ok(())
    }

    fn update(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.shared.state.lock().unwrap();
        change(&mut state);
        if state.paused
            || state.skips != 0
            || state.seek.is_some()
            || state.stopped
            || state.closing
        {
            state.clear_events();
            state.clear_schedule();
            state.snapshot.source_kinds = Arc::default();
        }
        self.shared.wake.notify_one();
    }

    pub fn pause(&self) {
        self.update(|s| s.paused = true);
    }

    pub fn blank(&self) {
        let mut state = self.shared.state.lock().unwrap();
        if state.snapshot.playing && !state.cancelled(state.id) {
            state.resume_after_blank = false;
            if state.blank {
                return;
            }
            state.blank = true;
            state.align = None;
            state.clear_alerts();
            self.shared.wake.notify_one();
        }
    }

    pub fn resume(&self) {
        self.update(|s| {
            if s.blank && !s.snapshot.blanked {
                s.resume_after_blank = true;
            } else {
                s.blank = false;
            }
            s.paused = false;
        });
    }

    pub fn next(&self) {
        self.update(|s| s.skips = (s.skips + 1).min(5000));
    }

    pub fn seek(&self, index: usize, offset_ms: u64) {
        self.update(|s| {
            s.seek = Some((index, offset_ms));
            s.paused = false;
            s.skips = 0;
        });
    }

    /// Mark a visible cue boundary on an autonomous loop without sending a seek.
    pub fn align_slots(&self, playback_id: u64, index: usize) -> bool {
        let mut state = self.shared.state.lock().unwrap();
        let s = &state.snapshot;
        if state.cancelled(playback_id)
            || !s.playing
            || !s.slots_active
            || s.uploading
            || s.event.is_some()
            || state.has_events()
            || state.blank
            || state.paused
            || state.seek.is_some()
            || state.skips != 0
            || !s.can_align(index)
        {
            return false;
        }
        state.align = Some((index, Instant::now()));
        self.shared.wake.notify_one();
        true
    }

    /// The worker clears and joins every output before publishing playing=false.
    pub fn stop(&self) {
        self.update(|s| s.stopped = true);
    }

    pub fn status(&self) -> Snapshot {
        self.shared.state.lock().unwrap().status()
    }

    pub fn shutdown(&mut self, keep_slots: bool) {
        self.update(|s| {
            s.closing = true;
            s.keep_slots = keep_slots;
        });
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.shutdown(false);
    }
}

fn collect_status(snapshot: &mut Snapshot, outputs: &[Dispatcher]) {
    snapshot.sent = 0;
    snapshot.routes.clear();
    for output in outputs {
        let status = output.status();
        snapshot.sent = snapshot.sent.saturating_add(status.sent);
        if snapshot.error.is_none() {
            snapshot.error.clone_from(&status.last_error);
        }
        snapshot.routes.push(status);
    }
}

impl Job {
    fn run(mut self, registry: &Registry, shared: &Shared) {
        let mut outputs = Vec::new();
        let mut clips = self.clips.take();
        let mut touched = false;
        let result = catch_unwind(AssertUnwindSafe(|| -> Result<()> {
            for output in self.outputs.drain(..) {
                outputs.push(Dispatcher::new(output)?);
            }
            if self.transport.current().is_none() {
                let mut snapshot = shared.state.lock().unwrap().snapshot.clone();
                let route = match clips.as_deref_mut() {
                    Some(panel) => EventOutput::Native(panel, &mut touched),
                    None => EventOutput::Stream(&outputs),
                };
                return self.finish_events(registry, shared, &mut snapshot, route);
            }
            if let Some(output) = clips.as_deref_mut() {
                return self.render_clips(registry, shared, output, &mut touched);
            }
            self.render(registry, shared, &outputs)
        }));
        let output_failed = matches!(&result, Ok(Err(e)) if e.is::<OutputFailure>());
        let mut error = match result {
            Err(_) => Some("Playback source panicked".into()),
            Ok(result) => result.err().map(|e| format!("{e:#}")),
        };

        {
            let mut state = shared.state.lock().unwrap();
            if self.id == state.id {
                state.snapshot.output_failed = output_failed
                    && !state.stopped
                    && !state.closing
                    && !state.blank
                    && !state.paused;
                state.stopped |= !state.closing;
                state.clear_events();
                state.clear_schedule();
                state.snapshot.source_kinds = Arc::default();
            }
        }
        if let Some(mut output) = clips
            && touched
            && !(error.is_none() && self.leave_slots(shared, output.as_mut()))
        {
            let black = self
                .wall
                .split(&self.black)
                .expect("validated wall")
                .remove(0);
            match catch_unwind(AssertUnwindSafe(|| output.send(&black))) {
                Ok(Ok(())) => (),
                failure => {
                    let reason = match failure {
                        Ok(Err(message)) => message,
                        _ => "Output failed to clear".into(),
                    };
                    error = Some(format!(
                        "{}. Display clear not confirmed. Reconnect the panel.",
                        error.unwrap_or(reason)
                    ));
                }
            }
        }
        if !outputs.is_empty() {
            let frames = self.wall.split(&self.black).expect("validated wall");
            for (output, frame) in outputs.iter().zip(frames) {
                output.invalidate();
                if self.idle_alert {
                    // Cancellation before the first send must leave an idle display untouched.
                    let status = output.status();
                    if !status.busy && status.sent == 0 && status.failed == 0 {
                        continue;
                    }
                }
                if let Err(message) = output.offer(frame) {
                    error.get_or_insert(message);
                }
            }
            for output in &mut outputs {
                if let Err(message) = output.shutdown() {
                    error.get_or_insert(message);
                }
            }
        }

        let mut state = shared.state.lock().unwrap();
        if self.id == state.id {
            state.clear_events();
            let snapshot = &mut state.snapshot;
            snapshot.clear_event();
            snapshot.source_kinds = Arc::default();
            snapshot.playing = false;
            snapshot.native_text = false;
            snapshot.native_program = false;
            snapshot.live_frames = false;
            snapshot.paused = false;
            snapshot.frame = self.black;
            snapshot.pending_frame = None;
            snapshot.error = error;
            snapshot.uploading = false;
            snapshot.starting_slot = false;
            snapshot.slots_active = false;
            if !snapshot.native {
                collect_status(snapshot, &outputs);
            }
        }
    }

    fn render(
        &mut self,
        registry: &Registry,
        shared: &Shared,
        outputs: &[Dispatcher],
    ) -> Result<()> {
        let mut current = None;
        let mut canvas = Canvas::default();
        let mut clock = Instant::now();
        let mut snapshot = Snapshot {
            playback_id: self.id,
            playing: true,
            size: self.wall.size(),
            frame: self.black.clone(),
            ..Snapshot::default()
        };

        loop {
            let (paused, skips, seek) = {
                let mut state =
                    self.hold_blank(shared, &mut snapshot, &mut EventOutput::Stream(outputs))?;
                if state.cancelled(self.id) {
                    return Ok(());
                }
                (
                    state.paused,
                    std::mem::take(&mut state.skips),
                    state.seek.take(),
                )
            };
            let interrupted = snapshot.clear_event();
            let delta = if current.is_none() || interrupted {
                0
            } else {
                clock.elapsed().as_millis() as u64
            };
            clock += Duration::from_millis(delta);
            let sought = seek.is_some_and(|(index, offset)| self.transport.seek(index, offset));
            if !sought {
                self.transport.advance(delta);
            }
            if paused {
                self.transport.pause();
            } else {
                self.transport.resume();
            }
            for _ in 0..skips {
                self.transport.next_cue();
            }
            let Some(position) = self.transport.current() else {
                return self.finish_events(
                    registry,
                    shared,
                    &mut snapshot,
                    EventOutput::Stream(outputs),
                );
            };
            let changed =
                current.is_none() || position.index != snapshot.index || skips > 0 || sought;
            let reset_smoothing = current
                .as_ref()
                .is_some_and(|scene: &pixel_core::PreparedScene| scene.smooth_frames())
                && (paused != snapshot.paused || position.elapsed_ms < snapshot.elapsed_ms);
            if changed || interrupted || reset_smoothing {
                for output in outputs {
                    output.invalidate();
                }
            }
            if changed {
                current = Some(self.project.prepare_clip_at(
                    registry,
                    self.transport.current_sequence().unwrap(),
                    position.index,
                    position.elapsed_ms,
                )?);
                snapshot.scene = self.project.scenes[position.scene_id].name.clone();
                snapshot.index = position.index;
            }
            if (changed || position.elapsed_ms < snapshot.elapsed_ms)
                && let Some(ms) = current.as_mut().unwrap().begin_cue()
            {
                self.transport.extend_current(ms);
            }
            let position = self.transport.current().unwrap();
            snapshot.duration_ms = position.duration_ms;
            if changed || interrupted {
                snapshot.set_sources(current.as_ref().unwrap());
                // Opening media and showing events must not consume the cue's display time.
                clock = Instant::now();
            }
            let scene = current.as_ref().unwrap();
            let redraw = interrupted
                || changed
                || reset_smoothing
                || (scene.animated() && snapshot.elapsed_ms != position.elapsed_ms);
            snapshot.paused = paused;
            snapshot.elapsed_ms = position.elapsed_ms;
            let tick = Instant::now();
            let mut frames = Vec::new();
            if redraw {
                scene.render(position.elapsed_ms, &mut canvas);
                if !outputs.is_empty() {
                    frames = self.wall.split(&canvas.rgb).map_err(anyhow::Error::msg)?;
                }
                snapshot.frame = Arc::new(std::mem::take(&mut canvas.rgb));
            }
            let mut state = shared.state.lock().unwrap();
            if state.cancelled(self.id) {
                return Ok(());
            }
            if state.blank || state.skips > 0 || state.seek.is_some() {
                continue;
            }
            for (output, frame) in outputs.iter().zip(frames) {
                if let Err(error) = output.offer_live(frame, scene.smooth_frames()) {
                    snapshot.error.get_or_insert(error);
                }
            }
            collect_status(&mut snapshot, outputs);
            if paused != state.paused {
                continue;
            }
            state.snapshot = snapshot.clone();
            if (!paused && state.has_events()) || !state.schedule.is_empty() || state.live.is_some()
            {
                drop(state);
                self.show_events(
                    registry,
                    shared,
                    &mut snapshot,
                    EventOutput::Stream(outputs),
                )?;
                continue;
            }
            let interval = if paused {
                50
            } else {
                (position.duration_ms - position.elapsed_ms).min(50)
            };
            let wait = Duration::from_millis(interval).saturating_sub(tick.elapsed());
            if !wait.is_zero() {
                drop(shared.wake.wait_timeout(state, wait).unwrap());
            }
        }
    }
}

#[cfg(test)]
mod tests;
