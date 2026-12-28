use super::history::{Decision, Origin, Ticket};
use super::{Playback, Shared, Snapshot, Start, State};
use crate::Project;
use anyhow::Result;
use pixel_core::{Scene, Transition};
use pixel_outputs::{ClipOutput, Dispatcher, Output};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

mod calendar;
pub(super) use calendar::Scheduled;
pub use calendar::{CalendarStatus, ScheduleRun};

const CAPACITY: usize = 8;
const MAX_AGE: Duration = Duration::from_secs(30);
pub const MAX_REPORT_CARDS: usize = 128;
pub const MAX_REPORT_MS: u64 = 300_000;
const MAX_SCHEDULE: usize = pixel_timeline::MAX_CUES;

fn valid_schedule(cues: &[Interrupt]) -> bool {
    (1..=MAX_SCHEDULE).contains(&cues.len())
        && cues
            .iter()
            .all(|cue| (10..=3_600_000).contains(&cue.duration_ms))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnqueueResult {
    Queued,
    Busy,
    Rejected,
}

#[derive(Clone, Debug)]
pub struct Interrupt {
    pub scene: Scene,
    pub duration_ms: u64,
    pub slot: Option<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SequenceEnd {
    Direct,
    Black,
}

#[derive(Clone, Copy, PartialEq)]
enum Cards {
    Regular,
    Report,
    AwaitingFrame,
}

enum BatchStep {
    First(Option<Ticket>),
    Continuation(Option<Origin>),
    ReportCard(Option<Origin>),
}

pub(super) struct Pending {
    source: Arc<AtomicU64>,
    event: Interrupt,
    remaining: VecDeque<Interrupt>,
    cards: Cards,
    end: SequenceEnd,
    pub(super) queued: Instant,
    lifetime: Duration,
    priority: u8,
    step: BatchStep,
    held: Arc<AtomicBool>,
}

impl Pending {
    pub(super) fn starts_alert(&self) -> bool {
        matches!(self.step, BatchStep::First(_))
    }

    fn continuation(&self) -> bool {
        matches!(self.step, BatchStep::Continuation(_))
    }

    fn origin(&self) -> Option<Origin> {
        match &self.step {
            BatchStep::First(ticket) => ticket.as_ref().map(Ticket::origin),
            BatchStep::Continuation(origin) | BatchStep::ReportCard(origin) => *origin,
        }
    }

    fn record(&self, decision: Decision) {
        if let BatchStep::First(Some(ticket)) = &self.step {
            ticket.set(decision);
        }
    }

    fn ready(&self) -> bool {
        self.cards != Cards::AwaitingFrame
            && (self.priority == u8::MAX || !self.held.load(Ordering::Relaxed))
    }
}

impl State {
    pub(super) fn clear_schedule(&mut self) {
        self.schedule.clear();
        if self.snapshot.scheduled {
            self.snapshot.clear_event();
            self.snapshot.source_kinds = Arc::default();
        }
    }

    pub(super) fn clear_events(&mut self) {
        if self.snapshot.event.is_some() && !self.snapshot.scheduled {
            self.snapshot.source_kinds = Arc::default();
        }
        self.live = None;
        self.live_transition = Transition::default();
        self.clear_alerts();
    }

    pub(super) fn clear_alerts(&mut self) {
        self.events.clear();
        self.event_generation = self.event_generation.wrapping_add(1);
    }

    pub(super) fn has_events(&self) -> bool {
        self.live.is_some() || !self.schedule.is_empty() || self.events.iter().any(Pending::ready)
    }

    fn owns_live(&self, scene: &Arc<Scene>) -> bool {
        self.live
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, scene))
    }

    fn can_interrupt(&self, id: u64) -> bool {
        self.can_show(id) && (!self.standalone || self.live.is_some() || !self.schedule.is_empty())
    }

    fn can_show(&self, id: u64) -> bool {
        self.can_schedule(id) && (!self.paused || !self.schedule.is_empty() || self.live.is_some())
    }

    fn can_schedule(&self, id: u64) -> bool {
        self.snapshot.playing
            && !self.blank
            && !self.cancelled(id)
            && self.skips == 0
            && self.seek.is_none()
    }

    fn expire_events(&mut self) {
        let now = Instant::now();
        self.events.retain(|p| {
            let expired = now.duration_since(p.queued) >= p.lifetime;
            if expired {
                p.record(Decision::Expired);
            }
            !expired
        });
    }

    fn release_report(&mut self) {
        if let Some(tail) = self
            .events
            .iter_mut()
            .find(|p| p.cards == Cards::AwaitingFrame)
        {
            tail.cards = Cards::Report;
            tail.queued = Instant::now();
            tail.lifetime = MAX_AGE;
        }
    }

    fn next_event(&mut self) -> Option<Pending> {
        // A failed or expired cue never released its report on the render thread.
        self.events.retain(|p| p.cards != Cards::AwaitingFrame);
        let index = self.events.iter().position(Pending::ready)?;
        let mut next = self.events.remove(index)?;
        if let Some(event) = next.remaining.pop_front() {
            // A card sequence yields to alerts between cards and occupies one queue entry.
            let report = next.cards == Cards::Report;
            self.events.insert(
                if next.priority == 0 {
                    index
                } else {
                    self.events.len()
                },
                Pending {
                    step: BatchStep::ReportCard(next.origin()),
                    event,
                    remaining: std::mem::take(&mut next.remaining),
                    end: std::mem::replace(&mut next.end, SequenceEnd::Direct),
                    cards: if report {
                        Cards::AwaitingFrame
                    } else {
                        Cards::Regular
                    },
                    source: next.source.clone(),
                    held: next.held.clone(),
                    queued: next.queued,
                    lifetime: Duration::MAX,
                    priority: 0,
                },
            );
            return Some(next);
        }
        // Reserve the group now, but keep its deadline until the first frame.
        let mut count = 0;
        for item in self
            .events
            .iter_mut()
            .skip(index)
            .take_while(|p| p.continuation())
        {
            item.priority = u8::MAX;
            count += 1;
        }
        if count > 0 && index > 0 {
            self.events.make_contiguous()[..index + count].rotate_right(count);
        }
        Some(next)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Resume {
    #[default]
    Exact,
    RecallSlot,
}

/// Dropping the handle resumes the playlist or stops a standalone scene.
pub struct LiveScene {
    shared: Weak<Shared>,
    scene: Arc<Scene>,
}

impl LiveScene {
    pub fn active(&self) -> bool {
        self.shared
            .upgrade()
            .is_some_and(|shared| shared.state.lock().unwrap().owns_live(&self.scene))
    }

    pub fn update(&mut self, scene: Scene) {
        self.update_with_transition(scene, Transition::default());
    }

    pub fn update_with_transition(&mut self, scene: Scene, transition: Transition) {
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        let mut state = shared.state.lock().unwrap();
        if state.owns_live(&self.scene) {
            self.scene = Arc::new(scene);
            state.live = Some(self.scene.clone());
            state.live_transition = transition;
            if state.snapshot.live_scene
                && !state
                    .snapshot
                    .source_kinds
                    .iter()
                    .eq(super::visible_kinds(&self.scene))
            {
                state.snapshot.source_kinds = Arc::default();
            }
            shared.wake.notify_one();
        }
    }
}

impl Drop for LiveScene {
    fn drop(&mut self) {
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        let mut state = shared.state.lock().unwrap();
        if state.owns_live(&self.scene) {
            if state.standalone && state.schedule.is_empty() {
                state.clear_events();
            } else {
                state.live = None;
                if state.snapshot.live_scene {
                    state.snapshot.source_kinds = Arc::default();
                }
            }
            shared.wake.notify_one();
        }
    }
}

#[derive(Clone)]
pub struct InterruptSender {
    shared: Weak<Shared>,
    generation: Arc<AtomicU64>,
    held: Arc<AtomicBool>,
    ticket: Option<Ticket>,
}

pub struct IdleAlert {
    owner: Weak<Shared>,
    generation: u64,
    source_generation: u64,
    pub(super) events: VecDeque<Pending>,
}

impl IdleAlert {
    pub(super) fn valid_for(&self, shared: &Arc<Shared>, state: &State) -> bool {
        self.owner.as_ptr() == Arc::as_ptr(shared)
            && !state.closing
            && !state.snapshot.playing
            && state.event_generation == self.generation
            && self.events.front().is_some_and(|p| {
                p.ready()
                    && p.source.load(Ordering::Relaxed) == self.source_generation
                    && p.queued.elapsed() < p.lifetime
            })
    }

    pub fn valid(&self) -> bool {
        self.owner
            .upgrade()
            .is_some_and(|shared| self.valid_for(&shared, &shared.state.lock().unwrap()))
    }
}

impl Playback {
    pub fn play_idle_alert(
        &self,
        project: Project,
        alert: IdleAlert,
        outputs: Vec<Box<dyn Output>>,
        clips: Option<Box<dyn ClipOutput>>,
    ) -> Result<()> {
        anyhow::ensure!(
            clips.is_none() || outputs.is_empty(),
            "Expected one playback route"
        );
        self.enqueue(project, outputs, clips, Start::Alert(alert), None)
    }

    pub fn play_schedule(
        &self,
        project: Project,
        cues: Vec<Interrupt>,
        outputs: Vec<Box<dyn Output>>,
        clips: Option<Box<dyn ClipOutput>>,
    ) -> Result<()> {
        self.play_run(project, cues.into(), outputs, clips)
    }

    pub fn play_run(
        &self,
        project: Project,
        cues: ScheduleRun,
        outputs: Vec<Box<dyn Output>>,
        clips: Option<Box<dyn ClipOutput>>,
    ) -> Result<()> {
        anyhow::ensure!(
            valid_schedule(&cues.cues),
            "Invalid schedule length or cue duration"
        );
        anyhow::ensure!(
            clips.is_none() || outputs.is_empty(),
            "Expected one playback route"
        );
        self.enqueue(project, outputs, clips, Start::Schedule(cues), None)
    }

    pub fn schedule(&self, playback_id: u64, cues: Vec<Interrupt>) -> bool {
        self.schedule_with_end(playback_id, cues, SequenceEnd::Direct)
    }

    pub fn schedule_with_end(
        &self,
        playback_id: u64,
        cues: Vec<Interrupt>,
        end: SequenceEnd,
    ) -> bool {
        self.schedule_run(playback_id, cues.into(), end)
    }

    pub fn schedule_run(&self, playback_id: u64, cues: ScheduleRun, end: SequenceEnd) -> bool {
        if !valid_schedule(&cues.cues) {
            return false;
        }
        let mut state = self.shared.state.lock().unwrap();
        if !state.can_schedule(playback_id)
            || (state.standalone && state.live.is_none() && state.schedule.is_empty())
            || state.schedule.len() + cues.cues.len() > MAX_SCHEDULE
        {
            return false;
        }
        let calendar = cues.calendar.is_some();
        let mut queue = cues.queue();
        queue.back_mut().unwrap().1 = end;
        if calendar {
            let index = state
                .schedule
                .iter()
                .position(|(c, _)| c.batch.is_none())
                .unwrap_or(state.schedule.len());
            let mut tail = state.schedule.split_off(index);
            state.schedule.append(&mut queue);
            state.schedule.append(&mut tail);
        } else {
            state.schedule.append(&mut queue);
        }
        self.shared.wake.notify_one();
        true
    }

    pub fn cancel_schedule(&self) {
        self.shared.state.lock().unwrap().clear_schedule();
        self.shared.wake.notify_one();
    }

    pub fn play_scene(
        &self,
        project: Project,
        scene: Scene,
        outputs: Vec<Box<dyn Output>>,
    ) -> Result<LiveScene> {
        self.start_scene(project, scene, outputs, None)
    }

    pub fn play_scene_clips(
        &self,
        project: Project,
        scene: Scene,
        output: Box<dyn ClipOutput>,
    ) -> Result<LiveScene> {
        self.start_scene(project, scene, vec![], Some(output))
    }

    fn start_scene(
        &self,
        project: Project,
        scene: Scene,
        outputs: Vec<Box<dyn Output>>,
        clips: Option<Box<dyn ClipOutput>>,
    ) -> Result<LiveScene> {
        let scene = Arc::new(scene);
        self.enqueue(project, outputs, clips, Start::Scene(scene.clone()), None)?;
        Ok(LiveScene {
            shared: Arc::downgrade(&self.shared),
            scene,
        })
    }

    pub fn show_live(&self, playback_id: u64, scene: Scene) -> Option<LiveScene> {
        self.show_live_with_resume(playback_id, scene, Resume::Exact)
    }

    pub fn show_live_with_resume(
        &self,
        playback_id: u64,
        scene: Scene,
        resume: Resume,
    ) -> Option<LiveScene> {
        self.show_live_with_transition(playback_id, scene, resume, Transition::default())
    }

    pub fn show_live_with_transition(
        &self,
        playback_id: u64,
        scene: Scene,
        resume: Resume,
        transition: Transition,
    ) -> Option<LiveScene> {
        let mut state = self.shared.state.lock().unwrap();
        if !state.can_interrupt(playback_id) || state.live.is_some() {
            return None;
        }
        if state.standalone {
            if resume != Resume::RecallSlot {
                return None;
            }
            state.clear_schedule();
        }
        let scene = Arc::new(scene);
        state.resume = resume;
        state.live = Some(scene.clone());
        state.live_transition = transition;
        self.shared.wake.notify_one();
        Some(LiveScene {
            shared: Arc::downgrade(&self.shared),
            scene,
        })
    }

    pub fn interrupts(&self) -> InterruptSender {
        InterruptSender::new(&self.shared)
    }

    pub fn cancel_interrupts(&self) {
        self.interrupts().cancel_interrupts();
    }

    pub fn interrupt(&self, event: Interrupt) -> bool {
        self.interrupt_many(vec![event])
    }

    pub fn interrupt_many(&self, events: Vec<Interrupt>) -> bool {
        let id = self.shared.state.lock().unwrap().id;
        self.interrupt_many_for(id, events)
    }

    pub fn interrupt_many_for(&self, playback_id: u64, events: Vec<Interrupt>) -> bool {
        self.interrupts().interrupt_many_for(playback_id, events)
    }
}

impl InterruptSender {
    fn new(shared: &Arc<Shared>) -> Self {
        Self {
            shared: Arc::downgrade(shared),
            generation: Arc::default(),
            held: Arc::default(),
            ticket: None,
        }
    }

    pub fn tracked(&self, ticket: Ticket) -> Self {
        Self {
            ticket: Some(ticket),
            ..self.clone()
        }
    }

    pub fn history(&self) -> Option<super::history::History> {
        self.shared.upgrade().map(|shared| shared.history.clone())
    }

    pub fn idle_alert(
        &self,
        playback_id: u64,
        events: Vec<Interrupt>,
        lifetime: Duration,
    ) -> Option<IdleAlert> {
        let events = self.batch(events, 0, lifetime, false)?;
        let shared = self.shared.upgrade()?;
        let state = shared.state.lock().unwrap();
        if state.id != playback_id || state.snapshot.playing || state.closing {
            return None;
        }
        Some(IdleAlert {
            owner: self.shared.clone(),
            generation: state.event_generation,
            source_generation: self.generation.load(Ordering::Relaxed),
            events,
        })
    }

    pub fn hold_pending(&self, hold: bool) {
        if self.held.load(Ordering::Relaxed) == hold {
            return;
        }
        if let Some(shared) = self.shared.upgrade() {
            let _guard = shared.state.lock().unwrap();
            self.held.store(hold, Ordering::Relaxed);
            shared.wake.notify_one();
        }
    }

    pub fn clear_pending(&self) {
        if let Some(shared) = self.shared.upgrade() {
            shared.state.lock().unwrap().events.retain_mut(|p| {
                if !Arc::ptr_eq(&p.source, &self.generation) {
                    return true;
                }
                p.remaining.clear();
                p.end = SequenceEnd::Direct;
                p.priority == u8::MAX
            });
        }
    }

    pub fn cancel_own(&self) {
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        let mut state = shared.state.lock().unwrap();
        state
            .events
            .retain(|p| !Arc::ptr_eq(&p.source, &self.generation));
        self.generation.fetch_add(1, Ordering::Relaxed);
        shared.wake.notify_one();
    }

    pub fn status(&self) -> Option<Snapshot> {
        Some(self.shared.upgrade()?.state.lock().unwrap().status())
    }

    pub fn cancel_interrupts(&self) {
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        let mut state = shared.state.lock().unwrap();
        state.clear_events();
        shared.wake.notify_one();
    }

    pub fn interrupt_many_for(&self, playback_id: u64, events: Vec<Interrupt>) -> bool {
        self.enqueue(playback_id, events, 5, MAX_AGE)
    }

    pub fn enqueue(
        &self,
        playback_id: u64,
        events: Vec<Interrupt>,
        priority: u8,
        lifetime: Duration,
    ) -> bool {
        self.try_enqueue(playback_id, events, priority, lifetime) == EnqueueResult::Queued
    }

    pub fn try_enqueue(
        &self,
        playback_id: u64,
        events: Vec<Interrupt>,
        priority: u8,
        lifetime: Duration,
    ) -> EnqueueResult {
        let priority = priority.min(u8::MAX - 1);
        let Some(batch) = self.batch(events, priority, lifetime, false) else {
            return EnqueueResult::Rejected;
        };
        self.queue(playback_id, batch, priority)
    }

    /// An invalid report is omitted and returns false, but its alert still competes normally.
    pub fn enqueue_with_report(
        &self,
        playback_id: u64,
        events: Vec<Interrupt>,
        priority: u8,
        lifetime: Duration,
        report: Vec<Interrupt>,
    ) -> bool {
        self.enqueue_with_report_end(
            playback_id,
            events,
            priority,
            lifetime,
            report,
            SequenceEnd::Direct,
        )
    }

    pub fn enqueue_with_report_end(
        &self,
        playback_id: u64,
        events: Vec<Interrupt>,
        priority: u8,
        lifetime: Duration,
        report: Vec<Interrupt>,
        end: SequenceEnd,
    ) -> bool {
        let priority = priority.min(u8::MAX - 1);
        let Some(mut batch) = self.batch(events, priority, lifetime, false) else {
            return false;
        };
        let valid = report.len() <= MAX_REPORT_CARDS
            && report
                .iter()
                .all(|e| e.slot.is_none() && (10..=10_000).contains(&e.duration_ms))
            && report.iter().map(|e| e.duration_ms).sum::<u64>() <= MAX_REPORT_MS;
        if valid && !report.is_empty() {
            let last = batch.back_mut().unwrap();
            last.cards = Cards::Report;
            last.end = end;
            last.remaining = report.into();
        }
        self.queue(playback_id, batch, priority) == EnqueueResult::Queued && valid
    }

    pub fn enqueue_cards(&self, playback_id: u64, events: Vec<Interrupt>) -> bool {
        self.enqueue_cards_with_end(playback_id, events, SequenceEnd::Direct)
    }

    pub fn enqueue_cards_with_end(
        &self,
        playback_id: u64,
        events: Vec<Interrupt>,
        end: SequenceEnd,
    ) -> bool {
        let Some(mut batch) = self.batch(events, 0, MAX_AGE, true) else {
            return false;
        };
        batch.front_mut().unwrap().end = end;
        self.queue(playback_id, batch, 0) == EnqueueResult::Queued
    }

    fn queue(&self, playback_id: u64, batch: VecDeque<Pending>, priority: u8) -> EnqueueResult {
        let Some(shared) = self.shared.upgrade() else {
            return EnqueueResult::Rejected;
        };
        let mut state = shared.state.lock().unwrap();
        state.expire_events();
        if !state.can_interrupt(playback_id) {
            return EnqueueResult::Rejected;
        }
        let mut pos = state.events.partition_point(|p| p.priority >= priority);
        let room = CAPACITY - batch.len();
        if pos > room {
            // A match hold can last indefinitely. Make room only for runnable batches.
            let held = |p: &Pending| p.priority != u8::MAX && p.held.load(Ordering::Relaxed);
            if !batch.front().is_some_and(Pending::ready)
                || state.events.iter().take(pos).filter(|p| held(p)).count() < pos - room
            {
                return EnqueueResult::Busy;
            }
            while pos > room {
                let end = state.events.iter().take(pos).rposition(held).unwrap() + 1;
                let mut start = end - 1;
                while state.events[start].continuation() {
                    start -= 1;
                }
                for item in state.events.drain(start..end) {
                    item.record(Decision::Displaced);
                }
                pos -= end - start;
            }
        }
        if state.events.len() > room {
            let mut end = room;
            while end > pos && state.events[end].continuation() {
                end -= 1;
            }
            if !batch.front().is_some_and(Pending::ready)
                && state.events.iter().skip(end).any(Pending::ready)
            {
                return EnqueueResult::Busy;
            }
            for item in state.events.drain(end..) {
                item.record(Decision::Displaced);
            }
        }
        if let Some(ticket) = &self.ticket {
            ticket.set(Decision::Queued);
        }
        for (i, pending) in batch.into_iter().enumerate() {
            state.events.insert(pos + i, pending);
        }
        shared.wake.notify_one();
        EnqueueResult::Queued
    }

    fn batch(
        &self,
        mut events: Vec<Interrupt>,
        priority: u8,
        lifetime: Duration,
        cards: bool,
    ) -> Option<VecDeque<Pending>> {
        if lifetime.is_zero()
            || events.is_empty()
            || events.len() > CAPACITY
            || events
                .iter()
                .any(|e| !(10..=10_000).contains(&e.duration_ms))
        {
            return None;
        }
        let queued = Instant::now();
        let mut remaining = if cards {
            events.split_off(1).into()
        } else {
            Default::default()
        };
        Some(
            events
                .into_iter()
                .enumerate()
                .map(|(i, event)| Pending {
                    event,
                    remaining: std::mem::take(&mut remaining),
                    end: SequenceEnd::Direct,
                    cards: Cards::Regular,
                    queued,
                    lifetime,
                    priority,
                    step: if i == 0 {
                        BatchStep::First(self.ticket.clone())
                    } else {
                        BatchStep::Continuation(self.ticket.as_ref().map(Ticket::origin))
                    },
                    held: self.held.clone(),
                    source: self.generation.clone(),
                })
                .collect(),
        )
    }
}

pub(super) enum EventOutput<'a> {
    Native(&'a mut dyn ClipOutput, &'a mut bool),
    Stream(&'a [Dispatcher]),
}

mod render;
#[cfg(test)]
mod tests;
