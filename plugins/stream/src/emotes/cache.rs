use std::{
    collections::HashMap,
    hash::Hash,
    sync::{
        Arc, LazyLock, Mutex, OnceLock,
        mpsc::{self, SyncSender},
    },
    task::Poll,
    thread,
    time::{Duration, Instant},
};

type Job = Box<dyn FnOnce() + Send>;
type Queue = SyncSender<Job>;

pub(super) static IMAGES: LazyLock<Queue> = LazyLock::new(|| workers(2, 32));
pub(super) static CATALOGS: LazyLock<Queue> = LazyLock::new(|| workers(3, 12));

fn workers(count: usize, capacity: usize) -> Queue {
    let (queue, tasks) = mpsc::sync_channel::<Job>(capacity);
    let tasks = Arc::new(Mutex::new(tasks));
    for _ in 0..count {
        let tasks = tasks.clone();
        let _ = thread::Builder::new().name("emotes".into()).spawn(move || {
            loop {
                let task = tasks.lock().unwrap().recv();
                let Ok(task) = task else { break };
                task();
            }
        });
    }
    queue
}

struct Slot<V> {
    result: Arc<OnceLock<Option<Arc<V>>>>,
    started: Instant,
    used: Instant,
}

pub(super) struct Cache<K, V, const N: usize>(HashMap<K, Slot<V>>);

impl<K, V, const N: usize> Default for Cache<K, V, N> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<K: Hash + Eq + Clone + Send + 'static, V: Send + Sync + 'static, const N: usize>
    Cache<K, V, N>
{
    pub(super) fn get(
        &mut self,
        key: K,
        jobs: &Queue,
        load: fn(K) -> Option<V>,
    ) -> Poll<Option<Arc<V>>> {
        let now = Instant::now();
        if let Some(slot) = self.0.get_mut(&key) {
            let result = slot.result.get();
            let ttl = if matches!(result, Some(Some(_))) {
                600
            } else {
                60
            };
            if now.duration_since(slot.started) < Duration::from_secs(ttl) {
                slot.used = now;
                return result.cloned().map_or(Poll::Pending, Poll::Ready);
            }
        } else if self.0.len() >= N {
            let oldest = self
                .0
                .iter()
                .min_by_key(|(_, slot)| slot.used)
                .unwrap()
                .0
                .clone();
            self.0.remove(&oldest);
        }

        let slot = Slot {
            result: Arc::default(),
            started: now,
            used: now,
        };
        let destination = Arc::downgrade(&slot.result);
        let request = key.clone();
        if jobs
            .try_send(Box::new(move || {
                if let Some(result) = destination.upgrade() {
                    let _ = result.set(load(request).map(Arc::new));
                }
            }))
            .is_err()
        {
            return Poll::Ready(None);
        }
        self.0.insert(key, slot);
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_and_failed_requests_are_coalesced_until_retry() {
        let (jobs, work) = mpsc::sync_channel(1);
        let mut cache = Cache::<u8, u8, 2>::default();
        assert!(cache.get(1, &jobs, |_| None).is_pending());
        assert!(cache.get(1, &jobs, Some).is_pending());
        assert_eq!(cache.get(2, &jobs, Some), Poll::Ready(None));
        work.try_recv().unwrap()();
        assert_eq!(cache.get(1, &jobs, Some), Poll::Ready(None));
        assert!(work.try_recv().is_err());
        cache.0.get_mut(&1).unwrap().started -= Duration::from_secs(61);
        assert!(cache.get(1, &jobs, Some).is_pending());
        work.try_recv().unwrap()();
        cache.0.get_mut(&1).unwrap().started -= Duration::from_secs(61);
        assert_eq!(cache.get(1, &jobs, Some), Poll::Ready(Some(Arc::new(1))));
        cache.0.get_mut(&1).unwrap().started -= Duration::from_secs(540);
        assert!(cache.get(1, &jobs, Some).is_pending());
    }

    #[test]
    fn evicted_and_dropped_jobs_skip_network_work() {
        let (jobs, work) = mpsc::sync_channel(2);
        let mut cache = Cache::<u8, u8, 1>::default();
        assert!(cache.get(1, &jobs, |_| panic!("evicted")).is_pending());
        assert!(cache.get(2, &jobs, |_| panic!("dropped")).is_pending());
        assert_eq!(cache.0.len(), 1);
        work.try_recv().unwrap()();
        drop(cache);
        work.try_recv().unwrap()();
    }
}
