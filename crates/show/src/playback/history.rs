use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::SystemTime,
};

const LIMIT: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Waiting(&'static str),
    Skipped(&'static str),
    Queued,
    Started,
    Canceled,
    Failed,
    Expired,
    Displaced,
}

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub id: u64,
    pub received: SystemTime,
    pub source: &'static str,
    pub kind: &'static str,
    pub decision: Decision,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Origin {
    pub source: &'static str,
    pub kind: &'static str,
}

#[derive(Default)]
struct Log {
    next: u64,
    rows: VecDeque<Entry>,
}

#[derive(Default, Clone)]
pub struct History(Arc<Mutex<Log>>);

impl History {
    pub fn track(&self, source: &'static str, kind: &'static str) -> Ticket {
        let mut log = self.0.lock().unwrap();
        log.next = log.next.wrapping_add(1);
        let id = log.next;
        if log.rows.len() == LIMIT {
            log.rows.pop_back();
        }
        log.rows.push_front(Entry {
            id,
            received: SystemTime::now(),
            source,
            kind,
            decision: Decision::Queued,
        });
        Ticket {
            active: Arc::new(Active {
                history: self.clone(),
                id,
            }),
            origin: Origin { source, kind },
        }
    }

    pub fn entries(&self) -> Vec<Entry> {
        self.0.lock().unwrap().rows.iter().copied().collect()
    }

    pub fn clear(&self) {
        self.0.lock().unwrap().rows.clear();
    }
}

struct Active {
    history: History,
    id: u64,
}

impl Active {
    fn update(&self, decision: Decision) {
        let mut log = self.history.0.lock().unwrap();
        if let Some(row) = log.rows.iter_mut().find(|r| r.id == self.id)
            && matches!(row.decision, Decision::Waiting(_) | Decision::Queued)
        {
            row.decision = decision;
        }
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        self.update(Decision::Canceled);
    }
}

#[derive(Clone)]
pub struct Ticket {
    active: Arc<Active>,
    origin: Origin,
}

impl Ticket {
    pub fn origin(&self) -> Origin {
        self.origin
    }

    pub fn set_output_kind(&mut self, kind: &'static str) {
        self.origin.kind = kind;
    }

    pub fn set(&self, decision: Decision) {
        self.active.update(decision);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_history_ignores_retired_tickets_and_preserves_outcomes() {
        let history = History::default();
        let retired = history.track("provider", "event");
        for _ in 0..LIMIT {
            history.track("provider", "event").set(Decision::Started);
        }
        retired.set(Decision::Expired);
        assert_eq!(history.entries().len(), LIMIT);
        assert!(
            history
                .entries()
                .iter()
                .all(|e| e.decision == Decision::Started)
        );
        let active = history.track("provider", "event");
        history.clear();
        history.track("provider", "event");
        active.set(Decision::Started);
        assert_eq!(history.entries()[0].decision, Decision::Canceled);
    }
}
