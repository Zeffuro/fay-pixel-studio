use super::super::events::banner;
use super::*;

#[test]
fn blank_clears_a_native_program_without_releasing_its_handle() -> Result<()> {
    let player = player()?;
    let (events, rx) = mpsc::channel();
    let mut held = player.play_scene_clips(
        project(&[], 0),
        Scene {
            name: "Clock".into(),
            layers: vec![Layer::new("test-clock", json!({}))],
        },
        Box::new(Recorder {
            events,
            gate: None,
            fail: false,
        }),
    )?;
    assert_eq!(next(&rx), (3, u64::MAX - 1));
    let active = wait(&player, |s| s.native_program && !s.uploading);
    player.blank();
    assert_eq!(next(&rx), (0, 0));
    let black = wait(&player, |s| s.blanked);
    assert!(held.active() && !black.native_program && !black.uploading);
    assert_eq!(black.frame.as_slice(), [[0; 3]; 2]);
    player.resume();
    assert_eq!(next(&rx), (3, u64::MAX - 1));
    wait(&player, |s| s.native_program && !s.uploading);
    player.blank();
    assert_eq!(next(&rx), (0, 0));
    wait(&player, |s| s.blanked);
    held.update(scene(120, 0));
    player.blank();
    assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    player.resume();
    assert_eq!(next(&rx), (60, 0));
    let back = wait(&player, |s| s.live_scene && !s.uploading);
    assert_eq!(back.playback_id, active.playback_id);
    assert!(held.active());
    drop(held);
    assert_eq!(next(&rx), (0, 0));
    wait(&player, |s| !s.playing);
    Ok(())
}

#[test]
fn blank_suspends_a_stored_loop_and_resumes_the_remaining_clip() -> Result<()> {
    let player = player()?;
    let rx = start_loop(&player, SlotPlan::recall(vec![4, 7]))?;
    let active = wait(&player, |s| s.slots_active && s.elapsed_ms >= 50);
    player.blank();
    assert_eq!(next(&rx), (0, 0));
    let blank = wait(&player, |s| s.blanked);
    assert!(!blank.slots_active && !player.align_slots(active.playback_id, 1));
    assert!(rx.recv_timeout(Duration::from_millis(800)).is_err());
    assert_eq!(player.status().elapsed_ms, blank.elapsed_ms);
    player.resume();
    assert_eq!(next(&rx), (40, (750 - blank.elapsed_ms).div_ceil(10) * 10));
    let back = wait(&player, |s| !s.blanked && !s.uploading);
    assert_eq!(back.playback_id, active.playback_id);
    assert_eq!(back.slot_writes, 0);
    assert_eq!(next(&rx), (7, 0));
    player.stop();
    assert_eq!(next(&rx), (0, 0));
    Ok(())
}

#[test]
fn replay_clear_waits_for_the_display_then_returns_to_the_stored_tail() -> Result<()> {
    let player = player()?;
    let (events, rx) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let mut doc = project(&[80, 120], 1800);
    doc.playlist_mut().looped = true;
    player.play_slots(
        doc,
        Box::new(Recorder {
            events,
            gate: Some(Gate::Clear(gate)),
            fail: false,
        }),
        SlotPlan::recall(vec![4, 7]),
    )?;
    assert_eq!(next(&rx), (4, 0));
    let base = wait(&player, |s| s.slots_active && s.elapsed_ms >= 70);
    assert!(player.schedule_with_end(
        base.playback_id,
        vec![banner(160, None, 150)],
        SequenceEnd::Black
    ));
    assert_eq!(next(&rx), (80, 150));
    assert_eq!(next(&rx), (0, 0));
    let black = player.status();
    assert!(black.uploading && black.scheduled);
    assert_eq!(black.frame[0][0], 160);
    assert_eq!(black.pending_frame.unwrap().pixels[0], [0; 3]);
    assert!(player.interrupt(banner(180, None, 150)));
    assert!(rx.recv_timeout(Duration::from_millis(450)).is_err());
    release.send(())?;
    assert_eq!(next(&rx), (90, 150));
    assert_eq!(next(&rx), (40, (1800 - black.elapsed_ms).div_ceil(10) * 10));
    let resumed = wait(&player, |s| s.event.is_none() && !s.uploading);
    assert_eq!(resumed.slot_writes, 0);
    assert_eq!(resumed.schedule_pending, 0);
    release.send(())?;
    player.stop();
    assert_eq!(next(&rx), (0, 0));
    Ok(())
}

#[test]
fn scheduled_clip_resumes_its_tail_and_then_the_stored_playlist_without_writes() -> Result<()> {
    let player = player()?;
    let plan = SlotPlan::recall(vec![4, 7]).with_events(vec![(9, None)]);
    let rx = start_loop(&player, plan)?;
    let base = wait(&player, |s| s.slots_active && s.elapsed_ms >= 50);
    assert!(player.schedule(base.playback_id, vec![banner(160, Some(9), 800)]));
    assert_eq!(next(&rx), (80, 800));
    let frozen = wait(&player, |s| s.scheduled && s.event_elapsed_ms >= 100);
    assert!(!player.align_slots(base.playback_id, 1));
    assert!(player.interrupt(banner(180, Some(9), 200)));
    assert_eq!(next(&rx), (9, 0));
    let (color, tail) = next(&rx);
    let resumed = wait(&player, |s| s.scheduled && !s.uploading);
    assert_eq!(color, 80);
    assert!(tail <= (800 - frozen.event_elapsed_ms).div_ceil(10) * 10);
    assert!(tail >= 800 - resumed.event_elapsed_ms);
    assert_eq!(next(&rx), (40, (750 - frozen.elapsed_ms).div_ceil(10) * 10));
    assert_eq!(next(&rx), (7, 0));
    let back = wait(&player, |s| s.slots_active);
    assert!(!back.scheduled && back.event.is_none());
    assert_eq!(back.slot_writes, 0);
    player.stop();
    assert_eq!(next(&rx), (0, 0));
    Ok(())
}

#[test]
fn long_scheduled_scene_streams_pixels_and_can_be_cancelled() -> Result<()> {
    let player = player()?;
    let (events, rx) = mpsc::channel();
    player.play_schedule(
        project(&[], 0),
        vec![banner(160, None, 3_600_000)],
        vec![],
        Some(Box::new(Recorder {
            events,
            gate: None,
            fail: false,
        })),
    )?;
    assert_eq!(next(&rx), (80, 0));
    let state = wait(&player, |s| {
        s.scheduled && s.live_frames && s.event_elapsed_ms > 0
    });
    assert_eq!(state.event_duration_ms, 3_600_000);
    player.cancel_schedule();
    let idle = wait(&player, |s| !s.playing);
    assert!(idle.error.is_none());
    assert_eq!(rx.try_iter().last(), Some((0, 0)));
    Ok(())
}

#[test]
fn cancelled_upload_cannot_publish_or_consume_the_replacement_schedule() -> Result<()> {
    let player = player()?;
    let (events, rx) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let mut doc = project(&[80], 5000);
    doc.playlist_mut().looped = true;
    player.play_slots(
        doc,
        Box::new(Recorder {
            events,
            gate: Some(Gate::Clip(gate)),
            fail: false,
        }),
        SlotPlan::recall(vec![4]),
    )?;
    assert_eq!(next(&rx), (4, 0));
    let id = player.status().playback_id;
    assert!(player.schedule(id, vec![banner(100, None, 800)]));
    assert_eq!(next(&rx), (50, 800));
    player.cancel_schedule();
    assert!(player.schedule(id, vec![banner(160, None, 600)]));
    release.send(())?;
    assert_eq!(next(&rx), (80, 600));
    let resumed = wait(&player, |s| s.scheduled && !s.uploading);
    assert_eq!(resumed.event.as_deref(), Some("Event 160"));
    assert_eq!(resumed.schedule_pending, 1);
    assert_eq!(resumed.schedule_cue, 2);
    player.stop();
    assert_eq!(next(&rx), (0, 0));
    Ok(())
}

struct Loop {
    color: u8,
    duration: u64,
}

impl Source for Loop {
    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        let value = if self.animated() {
            (ms % self.duration) as u8
        } else {
            0
        };
        pixels.fill([self.color, value, 0, 255]);
    }

    fn animated(&self) -> bool {
        self.duration > 0
    }

    fn loop_duration_ms(&self) -> Option<u64> {
        self.animated().then_some(self.duration)
    }
}

fn player() -> Result<Playback> {
    let mut registry = with_text();
    registry.add(Descriptor {
        id: "loop",
        title: "Loop",
        defaults: json!({}),
        fields: vec![],
        prepare: |settings, _| {
            let (color, duration) = serde_json::from_value(settings.clone())?;
            Ok(Box::new(Loop { color, duration }))
        },
    })?;
    Ok(Playback::new(Arc::new(registry)))
}

fn scene(color: u8, duration: u64) -> Scene {
    Scene {
        name: "Loop".into(),
        layers: vec![Layer::new("loop", json!([color, duration]))],
    }
}

#[test]
fn releasing_a_hold_during_an_alert_restarts_a_recalled_mixed_cue() -> Result<()> {
    struct Mixed(Recorder);
    impl Output for Mixed {
        fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
            self.0.send(frame)
        }
    }
    impl ClipOutput for Mixed {
        fn send_clip(&mut self, frames: &[(WireFrame, u16)]) -> Result<(), String> {
            self.0.send_clip(frames)
        }
        fn play_timed_clip(&mut self, frames: &[(WireFrame, u16)]) -> Result<Option<u8>, String> {
            self.send_clip(frames)?;
            Ok(match frames[0].0.pixels[0][0] {
                40 => Some(2),
                60 => Some(5),
                _ => None,
            })
        }
    }
    let player = player()?;
    let (events, rx) = mpsc::channel();
    let sink = Mixed(Recorder {
        events,
        gate: None,
        fail: false,
    });
    player.play_clips(project(&[80], 3000), Box::new(sink))?;
    assert_eq!(next(&rx), (40, 3000));
    let s = wait(&player, |s| {
        s.elapsed_ms >= 50 && s.recalled_slot == Some(2)
    });
    let held = player
        .show_live_with_resume(
            s.playback_id,
            scene(120, 500),
            crate::playback::Resume::RecallSlot,
        )
        .unwrap();
    assert_eq!(next(&rx), (60, 500));
    let manual = wait(&player, |s| s.live_scene && !s.uploading);
    assert_eq!(manual.recalled_slot, Some(5));
    assert!(player.interrupt(super::super::events::banner(160, None, 240)));
    assert_eq!(next(&rx), (80, 240));
    let alert = wait(&player, |s| {
        s.event.is_some() && !s.live_scene && !s.uploading
    });
    assert_eq!(alert.recalled_slot, None);
    drop(held);
    assert_eq!(next(&rx), (40, 3000));
    wait(&player, |s| s.event.is_none() && s.recalled_slot == Some(2));
    player.stop();
    assert_eq!(next(&rx), (0, 0));
    Ok(())
}

#[test]
fn draining_a_finished_list_rejects_late_scene_requests() -> Result<()> {
    let player = player()?;
    let (events, rx) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let mut doc = project(&[80], 100);
    doc.playlist_mut().looped = false;
    player.play_clips(
        doc,
        Box::new(Recorder {
            events,
            gate: Some(Gate::Clear(gate)),
            fail: false,
        }),
    )?;
    assert_eq!(next(&rx), (40, 100));
    assert_eq!(next(&rx), (0, 0));
    let status = player.status();
    assert!(status.playing && status.source_kinds.is_empty());
    assert!(player.show_live(status.playback_id, scene(70, 0)).is_none());
    release.send(())?;
    wait(&player, |s| !s.playing);
    Ok(())
}

#[test]
fn temporary_loop_runs_until_updated_and_static_replacement_is_sent_once() -> Result<()> {
    let player = player()?;
    let (events, rx) = mpsc::channel();
    let mut held = player.play_scene_clips(
        project(&[], 0),
        scene(80, 100),
        Box::new(Recorder {
            events,
            gate: None,
            fail: false,
        }),
    )?;
    assert_eq!(next(&rx), (40, 100));
    let running = wait(&player, |s| s.elapsed_ms >= 250);
    assert_eq!(running.frame[0][1], (running.elapsed_ms % 100) as u8);
    assert_eq!(running.sent, 1);
    held.update(scene(120, 0));
    assert_eq!(next(&rx), (60, 0));
    let updated = wait(&player, |s| s.frame[0][0] == 120 && s.elapsed_ms >= 100);
    assert_eq!(updated.sent, 2);
    assert_eq!(updated.playback_id, running.playback_id);
    drop(held);
    assert_eq!(next(&rx), (0, 0));
    assert!(wait(&player, |s| !s.playing).source_kinds.is_empty());
    Ok(())
}

#[test]
fn oversized_and_long_loops_use_live_pixels() -> Result<()> {
    let player = player()?;
    for (color, duration) in [(218, 500), (160, u64::MAX)] {
        let (events, rx) = mpsc::channel();
        let held = player.play_scene_clips(
            project(&[], 0),
            scene(color, duration),
            Box::new(Recorder {
                events,
                gate: None,
                fail: false,
            }),
        )?;
        assert_eq!(next(&rx), (color / 2, 0));
        assert_eq!(next(&rx), (color / 2, 0));
        drop(held);
        assert!(wait(&player, |s| !s.playing).error.is_none());
        assert_eq!(rx.try_iter().last(), Some((0, 0)));
    }
    Ok(())
}

#[test]
fn drop_during_ack_invalidates_sources_and_drains_only_the_current_upload() -> Result<()> {
    let player = player()?;
    let (release, gate) = mpsc::channel();
    let (events, rx) = mpsc::channel();
    let mut held = player.play_scene_clips(
        project(&[], 0),
        scene(100, 500),
        Box::new(Recorder {
            events,
            gate: Some(Gate::Clip(gate)),
            fail: false,
        }),
    )?;
    assert_eq!(next(&rx), (50, 500));
    held.update(scene(240, 1000));
    assert_eq!(player.status().source_kinds.as_slice(), ["loop"]);
    drop(held);
    assert!(player.status().source_kinds.is_empty());
    assert!(!player.interrupt(super::super::events::banner(160, None, 80)));
    release.send(())?;
    assert_eq!(next(&rx), (0, 0));
    let stopped = wait(&player, |s| !s.playing);
    assert_eq!(stopped.sent, 1);
    assert!(stopped.error.is_none());
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn update_during_upload_cannot_republish_stale_sources() -> Result<()> {
    let player = player()?;
    for fail in [true, false] {
        let (release, gate) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let mut held = player.play_scene_clips(
            project(&[], 0),
            scene(100, 500),
            Box::new(Recorder {
                events,
                gate: Some(Gate::Clip(gate)),
                fail,
            }),
        )?;
        assert_eq!(next(&rx), (50, 500));
        assert_eq!(player.status().source_kinds.as_slice(), ["loop"]);
        held.update(Scene {
            name: "Clock".into(),
            layers: vec![Layer::new("test-clock", json!({}))],
        });
        assert!(player.status().source_kinds.is_empty());
        release.send(())?;
        if !fail {
            assert_eq!(next(&rx), (3, u64::MAX - 1));
            let current = wait(&player, |s| !s.uploading);
            assert_eq!(current.source_kinds.as_slice(), ["test-clock"]);
            assert!(current.native_program);
        }
        drop(held);
        assert_eq!(next(&rx), (0, 0));
        let stopped = wait(&player, |s| !s.playing);
        assert!(stopped.source_kinds.is_empty());
        assert_eq!(
            stopped
                .error
                .as_deref()
                .is_some_and(|s| s.contains("missing ACK")),
            fail
        );
        assert!(rx.try_recv().is_err());
    }
    Ok(())
}
