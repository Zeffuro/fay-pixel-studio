use pixel_outputs::{Dispatcher, Output, VirtualOutput, WireFrame};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

fn frame(value: u8) -> WireFrame {
    WireFrame {
        panel_id: "A".into(),
        width: 1,
        height: 1,
        pixels: vec![[value; 3]],
    }
}

struct Gate {
    log: Sender<u8>,
    first: Option<Receiver<Result<(), String>>>,
}

impl Output for Gate {
    fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
        self.log.send(frame.pixels[0][0]).unwrap();
        match self.first.take() {
            Some(receiver) => receiver.recv_timeout(Duration::from_secs(5)).unwrap(),
            None => Ok(()),
        }
    }
}

#[test]
fn pending_blend_can_be_replaced_or_cancelled_before_the_device_is_ready() {
    struct Deferred {
        sent: Sender<u8>,
        waiting: Sender<()>,
    }
    impl Output for Deferred {
        fn transition_delay(&self) -> Duration {
            self.waiting.send(()).unwrap();
            Duration::from_secs(30)
        }
        fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
            self.sent.send(frame.pixels[0][0]).unwrap();
            Ok(())
        }
        fn send_transition(&mut self, _: &WireFrame, _: &WireFrame) -> Result<(), String> {
            panic!("sent a stale transition")
        }
    }
    let (sent, received) = mpsc::channel();
    let (waiting, delayed) = mpsc::channel();
    let mut worker =
        Dispatcher::new(Box::new(Deferred { sent, waiting }) as Box<dyn Output>).unwrap();
    let timeout = Duration::from_secs(3);
    worker.offer_live(frame(1), true).unwrap();
    assert_eq!(received.recv_timeout(timeout).unwrap(), 1);
    for n in 2..=3 {
        worker.offer_live(frame(n), true).unwrap();
        delayed.recv_timeout(timeout).unwrap();
        assert!(worker.status().pending);
    }
    worker.invalidate();
    worker.offer_live(frame(4), true).unwrap();
    assert_eq!(received.recv_timeout(timeout).unwrap(), 4);
    worker.shutdown().unwrap();
    assert_eq!(worker.status().dropped, 2);
}

#[test]
fn transitions_use_only_delivered_frames_within_one_scene() {
    struct Smooth {
        log: Sender<(Option<u8>, u8)>,
        release: Receiver<()>,
    }
    impl Output for Smooth {
        fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
            let n = frame.pixels[0][0];
            self.log.send((None, n)).unwrap();
            if n == 1 {
                self.release.recv_timeout(Duration::from_secs(3)).unwrap();
            }
            Ok(())
        }
        fn send_transition(
            &mut self,
            previous: &WireFrame,
            frame: &WireFrame,
        ) -> Result<(), String> {
            let n = frame.pixels[0][0];
            self.log.send((Some(previous.pixels[0][0]), n)).unwrap();
            if n == 4 {
                return Err("interrupted".into());
            }
            Ok(())
        }
    }
    let (log, seen) = mpsc::channel();
    let (resume, release) = mpsc::channel();
    let mut worker = Dispatcher::new(Box::new(Smooth { log, release }) as Box<dyn Output>).unwrap();
    let next = || seen.recv_timeout(Duration::from_secs(3)).unwrap();
    worker.offer_live(frame(1), true).unwrap();
    assert_eq!(next(), (None, 1));
    worker.offer_live(frame(2), true).unwrap();
    worker.offer_live(frame(3), true).unwrap();
    resume.send(()).unwrap();
    assert_eq!(next(), (Some(1), 3));
    worker.offer_live(frame(4), true).unwrap();
    assert_eq!(next(), (Some(3), 4));
    worker.offer_live(frame(5), true).unwrap();
    assert_eq!(next(), (None, 5));
    worker.invalidate();
    worker.offer_live(frame(6), true).unwrap();
    assert_eq!(next(), (None, 6));
    worker.offer(frame(7)).unwrap();
    assert_eq!(next(), (None, 7));
    worker.offer_live(frame(8), true).unwrap();
    assert_eq!(next(), (None, 8));
    assert_eq!(worker.shutdown().unwrap_err(), "interrupted");
    assert_eq!(worker.status().dropped, 1);
}

fn blocked_worker() -> (Dispatcher, Sender<Result<(), String>>, Receiver<u8>) {
    let (release, first) = mpsc::channel();
    let (log, seen) = mpsc::channel();
    let worker = Dispatcher::new(Gate {
        log,
        first: Some(first),
    })
    .unwrap();
    worker.offer(frame(1)).unwrap();
    assert_eq!(seen.recv_timeout(Duration::from_secs(5)).unwrap(), 1);
    (worker, release, seen)
}

#[test]
fn transient_driver_refreshes_stills_but_releases_invalidated_frames() {
    struct Temporary(Sender<u8>);
    impl Output for Temporary {
        fn refresh_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(20))
        }
        fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
            self.0.send(frame.pixels[0][0]).unwrap();
            Ok(())
        }
    }
    let (log, seen) = mpsc::channel();
    let mut worker = Dispatcher::new(Box::new(Temporary(log)) as Box<dyn Output>).unwrap();
    worker.offer(frame(11)).unwrap();
    for _ in 0..2 {
        assert_eq!(seen.recv_timeout(Duration::from_secs(2)).unwrap(), 11);
    }
    worker.invalidate();
    worker.offer(frame(19)).unwrap();
    while seen.recv_timeout(Duration::from_secs(2)).unwrap() != 19 {}
    worker.invalidate();
    assert!(seen.recv_timeout(Duration::from_millis(80)).is_err());
    worker.shutdown().unwrap();
}

#[test]
fn slow_panel_retains_only_latest_frame_while_another_panel_advances() {
    let (mut worker, release, seen) = blocked_worker();
    for n in 2..=100 {
        worker.offer(frame(n)).unwrap();
    }
    let status = worker.status();
    assert!(status.busy && status.pending);
    assert_eq!(status.dropped, 98);

    let preview = VirtualOutput::default();
    let mut other = Dispatcher::new(preview.clone()).unwrap();
    other.offer(frame(3)).unwrap();
    other.shutdown().unwrap();
    assert_eq!(preview.latest(), Some(frame(3)));

    release.send(Ok(())).unwrap();
    worker.shutdown().unwrap();
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), [100]);
    assert_eq!(worker.status().sent, 2);
    assert!(worker.status().stopped);
    assert!(worker.offer(frame(4)).is_err());
    worker.shutdown().unwrap();
}

#[test]
fn only_successful_delivery_suppresses_identical_updates() {
    let (mut worker, release, seen) = blocked_worker();
    worker.offer(frame(1)).unwrap();
    release.send(Ok(())).unwrap();
    worker.shutdown().unwrap();
    assert_eq!(seen.into_iter().count(), 0);
    assert_eq!(worker.status().duplicates, 1);

    let (mut worker, release, seen) = blocked_worker();
    worker.offer(frame(1)).unwrap();
    release.send(Err("offline".into())).unwrap();
    assert_eq!(worker.shutdown(), Err("offline".into()));
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), [1]);
    let status = worker.status();
    assert_eq!((status.sent, status.failed), (1, 1));
    assert_eq!(status.last_error.as_deref(), Some("offline"));
}

#[test]
fn invalidation_during_send_forgets_previous_and_pending_updates() {
    let (mut worker, release, seen) = blocked_worker();
    worker.offer(frame(2)).unwrap();
    worker.invalidate();
    assert!(!worker.status().pending);
    worker.offer(frame(1)).unwrap();
    release.send(Ok(())).unwrap();
    worker.shutdown().unwrap();
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), [1]);
    assert_eq!(worker.status().dropped, 1);
}

#[test]
fn dropping_dispatcher_drains_last_valid_frame() {
    let preview = VirtualOutput::default();
    let worker = Dispatcher::new(preview.clone()).unwrap();
    worker.offer(frame(2)).unwrap();
    assert!(
        worker
            .offer(WireFrame {
                width: 2,
                ..frame(3)
            })
            .is_err()
    );
    drop(worker);
    assert_eq!(preview.latest(), Some(frame(2)));
}

#[test]
fn failing_worker_is_reported_and_cannot_accept_more_frames() {
    struct Broken;
    impl Output for Broken {
        fn send(&mut self, _: &WireFrame) -> Result<(), String> {
            panic!("send failed")
        }
    }
    let mut worker = Dispatcher::new(Broken).unwrap();
    worker.offer(frame(1)).unwrap();
    assert!(worker.shutdown().is_err());
    let status = worker.status();
    assert!(status.stopped && !status.busy && !status.pending);
    assert_eq!(status.failed, 1);
    assert!(worker.offer(frame(2)).is_err());
}
