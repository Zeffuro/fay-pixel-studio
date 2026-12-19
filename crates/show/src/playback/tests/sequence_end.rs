use super::events::banner;
use super::*;

struct SlowRoute {
    log: mpsc::Sender<u8>,
    gate: Option<mpsc::Receiver<()>>,
}

impl Output for SlowRoute {
    fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
        let color = frame.pixels[0][0];
        let _ = self.log.send(color);
        if color == 80
            && let Some(gate) = self.gate.take()
        {
            gate.recv_timeout(Duration::from_secs(3))
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[test]
fn replay_clear_survives_a_busy_stream_route_before_a_new_alert() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let (log, rx) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let slow = SlowRoute {
        log,
        gate: Some(gate),
    };
    player.play(project(&[80], 10_000), vec![Box::new(slow)])?;
    let id = wait(&player, |s| s.sent > 0).playback_id;
    assert!(player.schedule_with_end(id, vec![banner(160, None, 130)], SequenceEnd::Black));
    while rx.recv_timeout(Duration::from_secs(2))? != 80 {}
    let boundary = wait(&player, |s| s.scheduled && s.event_elapsed_ms == 130);
    assert_eq!(boundary.frame[0], [0; 3]);
    assert!(player.interrupt(banner(180, None, 160)));
    thread::sleep(Duration::from_millis(510));
    assert!(player.status().scheduled);
    release.send(())?;
    assert_eq!(rx.recv_timeout(Duration::from_secs(2))?, 0);
    assert_eq!(rx.recv_timeout(Duration::from_secs(2))?, 90);
    let mut next = 90;
    while next == 90 {
        next = rx.recv_timeout(Duration::from_secs(2))?;
    }
    assert_eq!(next, 40);
    let base = wait(&player, |s| s.event.is_none());
    assert!(base.elapsed_ms < boundary.elapsed_ms + 200);
    player.stop();
    Ok(())
}

#[test]
fn replay_clear_cancels_without_removing_a_replacement_or_finishing_an_unrelated_batch()
-> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    player.preview_at(project(&[80], 10_000), 0, 0)?;
    let id = wait(&player, |s| s.playing).playback_id;
    let feed = player.interrupts();
    assert!(player.schedule_with_end(id, vec![banner(160, None, 160)], SequenceEnd::Black));
    wait(&player, |s| s.scheduled && s.event_elapsed_ms == 160);
    player.cancel_schedule();
    assert!(player.schedule(id, vec![banner(120, None, 1000)]));
    wait(&player, |s| s.scheduled && s.frame[0][0] == 120);
    assert!(feed.enqueue_with_report_end(
        id,
        vec![banner(100, None, 80)],
        7,
        Duration::from_secs(5),
        vec![banner(140, None, 150)],
        SequenceEnd::Black,
    ));
    let clear = wait(&player, |s| {
        s.event_elapsed_ms == 150 && s.frame[0] == [0; 3]
    });
    assert_eq!(clear.event.as_deref(), Some("Event 140"));
    assert_eq!(clear.schedule_pending, 1);
    feed.cancel_own();
    let resumed = wait(&player, |s| s.scheduled && s.frame[0][0] == 120);
    assert_eq!(resumed.schedule_pending, 1);
    player.stop();
    Ok(())
}
