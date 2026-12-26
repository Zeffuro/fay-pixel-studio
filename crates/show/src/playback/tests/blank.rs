use super::events::banner;
use super::*;

#[test]
fn blank_freezes_a_paused_stream_and_resume_redraws_it() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let output = VirtualOutput::default();
    player.play(project(&[80], 10_000), vec![Box::new(output.clone())])?;
    wait(&player, |s| s.sent > 0);
    player.pause();
    let paused = wait(&player, |s| s.paused);
    player.blank();
    let blank = wait(&player, |s| s.blanked);
    assert!(blank.sent > paused.sent);
    assert!(blank.playing && blank.paused);
    assert_eq!(blank.frame.as_slice(), [[0; 3]; 2]);
    assert_eq!(output.latest().unwrap().pixels, [[0; 3]; 2]);
    assert_eq!(blank.elapsed_ms, paused.elapsed_ms);
    player.resume();
    let back = wait(&player, |s| !s.blanked && !s.paused && s.sent > blank.sent);
    assert_eq!(back.playback_id, paused.playback_id);
    assert_eq!(back.frame[0][0], 80);
    assert_eq!(output.latest().unwrap().pixels[0][0], 40);
    player.blank();
    wait(&player, |s| s.blanked);
    player.stop();
    let stopped = wait(&player, |s| !s.playing);
    assert!(!stopped.blanked);
    assert_eq!(output.latest().unwrap().pixels, [[0; 3]; 2]);
    Ok(())
}

#[test]
fn blank_waits_for_every_route_even_if_resume_arrives_during_a_busy_send() -> Result<()> {
    struct Busy {
        log: mpsc::Sender<u8>,
        release: Option<mpsc::Receiver<()>>,
    }
    impl Output for Busy {
        fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
            let _ = self.log.send(frame.pixels[0][0]);
            if let Some(release) = self.release.take() {
                release
                    .recv_timeout(Duration::from_secs(3))
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        }
    }
    for action in ["resume", "stop", "replace"] {
        let player = Playback::new(Arc::new(registry()));
        let mut show = project(&[80], 10_000);
        show.panels.push(Panel::new("two", 1, 2, 1));
        let (log, rx) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let slow = Busy {
            log,
            release: Some(gate),
        };
        let fast = VirtualOutput::default();
        player.play(show, vec![Box::new(slow), Box::new(fast.clone())])?;
        let next = || rx.recv_timeout(Duration::from_secs(3));
        assert_eq!(next()?, 40);
        wait(&player, |_| {
            fast.latest().is_some_and(|f| f.pixels[0][0] == 40)
        });
        player.blank();
        let pending = wait(&player, |_| fast.latest().unwrap().pixels[0] == [0; 3]);
        assert!(!pending.blanked && pending.playing);
        assert_eq!(pending.frame[0][0], 80);
        match action {
            "resume" => player.resume(),
            "stop" => player.stop(),
            _ => player.play(project(&[120], 10_000), vec![])?,
        }
        release.send(())?;
        assert_eq!(next()?, 0);
        match action {
            "resume" => {
                assert_eq!(next()?, 40);
                assert!(!player.status().blanked);
                player.stop();
                wait(&player, |s| !s.playing);
            }
            "stop" => {
                wait(&player, |s| !s.playing && !s.blanked);
            }
            _ => {
                let new = wait(&player, |s| s.frame[0][0] == 120);
                assert_ne!(new.playback_id, pending.playback_id);
                assert!(!new.blanked);
            }
        }
    }
    Ok(())
}

#[test]
fn confirmed_black_can_refresh_while_another_route_finishes_its_initial_send() -> Result<()> {
    struct Refresh {
        remaining: usize,
        blocked: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
    }
    impl Output for Refresh {
        fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
            if frame.pixels[0] == [0; 3] && self.remaining > 0 {
                self.remaining -= 1;
                if self.remaining == 0 {
                    self.blocked.send(()).map_err(|e| e.to_string())?;
                    self.release
                        .recv_timeout(Duration::from_secs(3))
                        .map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        }
        fn refresh_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(25))
        }
    }
    let player = Playback::new(Arc::new(registry()));
    let mut show = project(&[80], 10_000);
    show.panels.push(Panel::new("two", 1, 2, 1));
    let (blocked, waiting) = mpsc::channel();
    let (refresh, on_refresh) = mpsc::channel();
    let (initial, on_initial) = mpsc::channel();
    player.play(
        show,
        vec![
            Box::new(Refresh {
                remaining: 2,
                blocked: blocked.clone(),
                release: on_refresh,
            }),
            Box::new(Refresh {
                remaining: 1,
                blocked,
                release: on_initial,
            }),
        ],
    )?;
    wait(&player, |s| s.sent >= 2);
    player.blank();
    waiting.recv_timeout(Duration::from_secs(3))?;
    waiting.recv_timeout(Duration::from_secs(3))?;
    assert!(!player.status().blanked);
    initial.send(())?;
    wait(&player, |s| s.blanked);
    refresh.send(())?;
    player.stop();
    wait(&player, |s| !s.playing);
    Ok(())
}

#[test]
fn failed_stream_blank_or_refresh_ends_playback_and_reports_the_error() -> Result<()> {
    struct RejectBlack(bool);
    impl Output for RejectBlack {
        fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
            if frame.pixels[0] == [0; 3] && !std::mem::take(&mut self.0) {
                return Err("black failed".into());
            }
            Ok(())
        }
        fn refresh_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(150))
        }
    }
    for accept_first in [false, true] {
        let player = Playback::new(Arc::new(registry()));
        player.play(
            project(&[80], 10_000),
            vec![Box::new(RejectBlack(accept_first))],
        )?;
        wait(&player, |s| s.sent > 0);
        player.blank();
        let failed = wait(&player, |s| !s.playing || (!accept_first && s.blanked));
        assert!(!failed.playing && !failed.blanked);
        let error = failed.error.unwrap();
        assert!(error.contains("black failed") && error.contains("clear not confirmed"));
    }
    Ok(())
}

#[test]
fn blank_discards_the_active_and_queued_alerts_and_rejects_inserts() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    player.preview_at(project(&[80, 120], 10_000), 1, 2000)?;
    let id = wait(&player, |s| s.index == 1).playback_id;
    let first = banner(160, None, 5000);
    let second = banner(100, None, 5000);
    assert!(player.interrupt_many(vec![first.clone(), second.clone()]));
    let alert = wait(&player, |s| s.frame[0][0] == 160);
    player.blank();
    assert!(!player.interrupt(first.clone()));
    let blank = wait(&player, |s| s.blanked);
    assert!(blank.event.is_none() && blank.source_kinds.is_empty());
    assert_eq!(blank.frame.as_slice(), [[0; 3]; 2]);
    assert!(!player.schedule(id, vec![first.clone()]));
    assert!(player.show_live(id, second.scene).is_none());
    player.resume();
    let resumed = wait(&player, |s| !s.blanked);
    assert!(resumed.event.is_none());
    assert_eq!(resumed.index, 1);
    assert_eq!(resumed.frame[0][0], 120);
    assert!(resumed.elapsed_ms >= alert.elapsed_ms);
    assert!(player.interrupt(first));
    wait(&player, |s| s.frame[0][0] == 160);
    Ok(())
}

#[test]
fn blank_keeps_a_scheduled_program_at_the_same_cue() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    player.play_schedule(
        project(&[], 0),
        vec![banner(160, None, 5000), banner(120, None, 5000)],
        vec![],
        None,
    )?;
    let on_air = wait(&player, |s| s.scheduled && s.event_elapsed_ms > 0);
    player.blank();
    let blank = wait(&player, |s| s.blanked);
    assert_eq!(blank.schedule_pending, 2);
    assert!(!player.schedule(blank.playback_id, vec![banner(90, None, 5000)]));
    player.resume();
    let resumed = wait(&player, |s| s.scheduled && !s.blanked);
    assert_eq!(resumed.schedule_cue, on_air.schedule_cue);
    assert!(resumed.event_elapsed_ms >= on_air.event_elapsed_ms);
    assert_eq!(resumed.frame[0][0], 160);
    player.cancel_schedule();
    wait(&player, |s| !s.playing);
    Ok(())
}

#[test]
fn a_new_playlist_replaces_a_blanked_standalone_session() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let live = player.play_scene(project(&[], 0), banner(90, None, 1000).scene, vec![])?;
    wait(&player, |s| s.live_scene);
    player.blank();
    let blank = wait(&player, |s| s.blanked);
    assert!(live.active());
    player.play(project(&[120], 10_000), vec![])?;
    let new = wait(&player, |s| s.frame[0][0] == 120);
    assert_ne!(blank.playback_id, new.playback_id);
    assert!(!live.active() && !new.blanked);
    Ok(())
}

#[test]
fn a_blank_idle_alert_holds_black_until_resume_then_finishes() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let alert = player
        .interrupts()
        .idle_alert(
            0,
            vec![banner(160, None, 3000), banner(120, None, 3000)],
            Duration::from_secs(10),
        )
        .unwrap();
    player.play_idle_alert(project(&[], 0), alert, vec![], None)?;
    wait(&player, |s| s.frame[0][0] == 160);
    player.blank();
    let blank = wait(&player, |s| s.blanked);
    assert!(blank.playing && blank.event.is_none());
    player.resume();
    let stopped = wait(&player, |s| !s.playing);
    assert!(!stopped.blanked && stopped.error.is_none());
    Ok(())
}

#[test]
fn dropping_a_blanked_standalone_handle_still_ends_the_session() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let held = player.play_scene(project(&[], 0), banner(90, None, 1000).scene, vec![])?;
    wait(&player, |s| s.live_scene);
    player.blank();
    wait(&player, |s| s.blanked);
    drop(held);
    let stopped = wait(&player, |s| !s.playing);
    assert!(!stopped.blanked && stopped.error.is_none());
    Ok(())
}

#[test]
fn failed_native_blank_reports_the_failure_and_does_not_claim_success() -> Result<()> {
    struct RejectClear;
    impl Output for RejectClear {
        fn send(&mut self, _: &WireFrame) -> Result<(), String> {
            Err("black not accepted".into())
        }
    }
    impl ClipOutput for RejectClear {
        fn send_clip(&mut self, _: &[(WireFrame, u16)]) -> Result<(), String> {
            Ok(())
        }
    }
    let player = Playback::new(Arc::new(registry()));
    player.play_clips(project(&[80], 10_000), Box::new(RejectClear))?;
    wait(&player, |s| s.sent == 1);
    player.blank();
    let failed = wait(&player, |s| !s.playing || s.blanked);
    assert!(!failed.playing && !failed.blanked);
    assert!(
        !failed.output_failed,
        "a rejected Blank must not relight the display"
    );
    let error = failed.error.unwrap();
    assert!(error.contains("black not accepted") && error.contains("clear not confirmed"));
    Ok(())
}
