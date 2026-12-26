use crate::WireFrame;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub trait Output: Send + 'static {
    /// Implementations must bound their I/O time. Shutdown joins the active send.
    fn send(&mut self, frame: &WireFrame) -> Result<(), String>;

    fn transition_delay(&self) -> Duration {
        Duration::ZERO
    }

    fn send_transition(&mut self, _previous: &WireFrame, frame: &WireFrame) -> Result<(), String> {
        self.send(frame)
    }

    fn send_live(&mut self, previous: Option<&WireFrame>, frame: &WireFrame) -> Result<(), String> {
        match previous {
            Some(from) => self.send_transition(from, frame),
            None => self.send(frame),
        }
    }

    fn refresh_interval(&self) -> Option<Duration> {
        None
    }
}

impl Output for Box<dyn Output> {
    fn transition_delay(&self) -> Duration {
        (**self).transition_delay()
    }

    fn send_transition(&mut self, previous: &WireFrame, frame: &WireFrame) -> Result<(), String> {
        (**self).send_transition(previous, frame)
    }

    fn refresh_interval(&self) -> Option<Duration> {
        (**self).refresh_interval()
    }
    fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
        (**self).send(frame)
    }
}

#[derive(Default, Clone)]
pub struct VirtualOutput {
    last: Arc<Mutex<Option<WireFrame>>>,
}

impl VirtualOutput {
    pub fn latest(&self) -> Option<WireFrame> {
        self.last.lock().unwrap().clone()
    }
}

impl Output for VirtualOutput {
    fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
        frame.validate()?;
        *self.last.lock().unwrap() = Some(frame.clone());
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    pub last_write: Option<(Instant, Duration)>,
    pub sent: u64,
    pub dropped: u64,
    pub duplicates: u64,
    pub failed: u64,
    pub consecutive_failures: u64,
    pub last_error: Option<String>,
    pub busy: bool,
    pub pending: bool,
    pub stopped: bool,
}

impl Status {
    pub fn record_frame(&mut self, start: Instant, end: Instant) {
        self.sent = self.sent.saturating_add(1);
        self.consecutive_failures = 0;
        self.last_write = Some((end, end.saturating_duration_since(start)));
    }

    fn record_error(&mut self, error: String) {
        self.failed = self.failed.saturating_add(1);
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        self.last_error = Some(error);
    }
}

#[derive(Default)]
struct State {
    next: Option<(WireFrame, bool)>,
    invalidate: bool,
    closing: bool,
    status: Status,
}

impl State {
    fn discard(&mut self) {
        if self.next.take().is_some() {
            self.status.dropped = self.status.dropped.saturating_add(1);
        }
    }
}

#[derive(Default)]
struct Mailbox {
    state: Mutex<State>,
    ready: Condvar,
}

impl Mailbox {
    fn run(&self, mut output: impl Output) {
        let mut last: Option<(WireFrame, bool)> = None;
        let mut refresh: Option<Instant> = None;
        loop {
            let frame = {
                let mut state = self.state.lock().unwrap();
                while state.next.is_none() && !state.closing {
                    if let Some(deadline) = refresh
                        && !state.invalidate
                    {
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            break;
                        }
                        state = self.ready.wait_timeout(state, remaining).unwrap().0;
                    } else {
                        state = self.ready.wait(state).unwrap();
                    }
                }
                if std::mem::take(&mut state.invalidate) {
                    last = None;
                    refresh = None;
                }
                if matches!((&last, &state.next), (Some((_, true)), Some((_, true))))
                    && !state.closing
                {
                    let delay = output.transition_delay();
                    if !delay.is_zero() {
                        drop(self.ready.wait_timeout(state, delay).unwrap());
                        continue;
                    }
                }
                let due = refresh.is_some_and(|t| Instant::now() >= t);
                let frame = match state.next.take() {
                    Some(frame) => frame,
                    None if due && !state.closing => last.take().unwrap(),
                    None => return,
                };
                if !due && last.as_ref() == Some(&frame) {
                    state.status.duplicates = state.status.duplicates.saturating_add(1);
                    continue;
                }
                state.status.busy = true;
                frame
            };
            let previous = last
                .as_ref()
                .and_then(|(from, smooth)| (*smooth && frame.1).then_some(from));
            let begin = Instant::now();
            let result = output.send_live(previous, &frame.0);
            let completed = Instant::now();
            let mut state = self.state.lock().unwrap();
            state.status.busy = false;
            match result {
                Ok(()) => {
                    state.status.record_frame(begin, completed);
                    refresh = output
                        .refresh_interval()
                        .and_then(|d| Instant::now().checked_add(d.max(Duration::from_millis(10))));
                    last = Some(frame);
                }
                Err(error) => {
                    last = None;
                    refresh = None;
                    state.status.record_error(error);
                }
            }
        }
    }
}

/// One independent output worker with at most one waiting frame.
pub struct Dispatcher {
    mailbox: Arc<Mailbox>,
    worker: Option<JoinHandle<()>>,
}

impl Dispatcher {
    pub fn new(output: impl Output) -> io::Result<Self> {
        let mailbox = Arc::new(Mailbox::default());
        let receiver = mailbox.clone();
        let worker = thread::Builder::new()
            .name("panel-output".into())
            .spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(|| receiver.run(output)));
                let mut state = receiver.state.lock().unwrap();
                if result.is_err() {
                    state.status.record_error("Output worker panicked".into());
                    state.discard();
                }
                state.status.busy = false;
                state.status.stopped = true;
            })?;
        Ok(Self {
            mailbox,
            worker: Some(worker),
        })
    }

    pub fn offer(&self, frame: WireFrame) -> Result<(), String> {
        self.offer_live(frame, false)
    }

    pub fn offer_live(&self, frame: WireFrame, smooth: bool) -> Result<(), String> {
        frame.validate()?;
        let mut state = self.mailbox.state.lock().unwrap();
        if state.closing || state.status.stopped {
            return Err(state
                .status
                .last_error
                .clone()
                .unwrap_or_else(|| "Output closed".into()));
        }
        state.discard();
        state.next = Some((frame, smooth));
        self.mailbox.ready.notify_one();
        Ok(())
    }

    pub fn status(&self) -> Status {
        let state = self.mailbox.state.lock().unwrap();
        Status {
            pending: state.next.is_some(),
            ..state.status.clone()
        }
    }

    /// Discard queued work and force the next update, even during a send.
    pub fn invalidate(&self) {
        let mut state = self.mailbox.state.lock().unwrap();
        state.discard();
        state.invalidate = true;
        self.mailbox.ready.notify_one();
    }

    /// Drain the latest frame and report the last failure, including earlier failed sends.
    pub fn shutdown(&mut self) -> Result<(), String> {
        if let Some(worker) = self.worker.take() {
            self.mailbox.state.lock().unwrap().closing = true;
            self.mailbox.ready.notify_one();
            worker
                .join()
                .map_err(|_| "Output worker panicked".to_owned())?;
        }
        match self.status().last_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl Drop for Dispatcher {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}
