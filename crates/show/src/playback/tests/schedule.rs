use super::events::banner;
use super::*;

#[test]
fn calendar_skips_missed_steps_and_protects_the_remaining_window() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    player.play(project(&[10], 10_000), vec![])?;
    let id = wait(&player, |s| s.playing).playback_id;
    let start = std::time::SystemTime::now() - Duration::from_millis(1350);
    let run = ScheduleRun::calendar(vec![cue(50, 1000), cue(90, 1200)], start, true);
    assert!(player.schedule_run(id, run, SequenceEnd::Direct));
    let now = wait(&player, |s| s.scheduled);
    assert_eq!(now.frame[0][0], 90);
    assert!(now.event_elapsed_ms >= 350);
    assert!(player.interrupt(cue(230, 300)));
    let next = wait(&player, |s| s.frame.first().is_some_and(|p| p[0] == 230));
    assert_eq!(next.schedule_pending, 0);
    assert!(start.elapsed()?.as_millis() >= 2200);
    wait(&player, |s| s.event.is_none() && s.playing);
    Ok(())
}

fn cue(color: u8, ms: u64) -> Interrupt {
    banner(color, None, ms)
}

#[test]
fn scheduled_batches_pause_for_alerts_and_resume_the_exact_cue_before_the_playlist() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    player.preview_at(project(&[80, 120], 10_000), 1, 2000)?;
    let id = wait(&player, |s| s.elapsed_ms >= 2000).playback_id;
    assert!(player.schedule(id, vec![cue(150, 700), cue(160, 200)]));
    let first = wait(&player, |s| s.scheduled && s.event_elapsed_ms >= 150);
    assert_eq!(first.schedule_pending, 2);
    assert_eq!(first.schedule_cue, 1);
    assert_eq!(first.event_duration_ms, 700);
    assert_eq!(first.event.as_deref(), Some("Event 150"));
    assert_eq!(first.frame[0], [150, first.event_elapsed_ms as u8, 0]);
    assert!(player.schedule(id, vec![cue(170, 200)]));
    assert!(player.interrupt(cue(230, 900)));
    let alert = wait(&player, |s| s.event.as_deref() == Some("Event 230"));
    assert!(!alert.scheduled && !alert.live_scene);
    assert_eq!(alert.schedule_pending, 3);
    assert_eq!(alert.interrupted_schedule, first.event);
    assert_eq!(alert.schedule_cue, first.schedule_cue);
    assert_eq!(alert.event_duration_ms, 900);
    assert_eq!(alert.elapsed_ms, first.elapsed_ms);
    let resumed = wait(&player, |s| s.scheduled);
    assert_eq!(resumed.event, first.event);
    assert!(resumed.interrupted_schedule.is_none());
    assert_eq!(resumed.schedule_cue, first.schedule_cue);
    assert!(resumed.event_elapsed_ms >= first.event_elapsed_ms);
    assert!(resumed.event_elapsed_ms < first.event_elapsed_ms + 200);
    assert_eq!(resumed.frame[0], [150, resumed.event_elapsed_ms as u8, 0]);
    for (count, color) in [(2, 160), (1, 170)] {
        let next = wait(&player, |s| s.scheduled && s.frame[0][0] == color);
        assert_eq!(next.schedule_pending, count);
        assert_eq!(next.schedule_cue, 4 - count as u64);
        assert_eq!(next.elapsed_ms, first.elapsed_ms);
    }
    let base = wait(&player, |s| s.event.is_none() && s.frame[0][0] == 120);
    assert_eq!(base.schedule_pending, 0);
    assert_eq!(base.schedule_cue, 3);
    assert!(!base.scheduled);
    assert_eq!((base.event_elapsed_ms, base.event_duration_ms), (0, 0));
    assert_eq!((base.index, base.duration_ms), (1, 10_000));
    assert!((first.elapsed_ms..first.elapsed_ms + 200).contains(&base.elapsed_ms));
    Ok(())
}

#[test]
fn manual_takeover_converts_an_idle_schedule_to_a_standalone_hold() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    player.play_schedule(project(&[], 0), vec![cue(80, 10_000)], vec![], None)?;
    let current = wait(&player, |s| s.scheduled);
    assert!(current.schedule_standalone);
    assert!(
        player
            .show_live(current.playback_id, cue(90, 0).scene)
            .is_none()
    );
    assert_eq!(player.status().schedule_pending, 1);
    let manual = player
        .show_live_with_resume(current.playback_id, cue(100, 0).scene, Resume::RecallSlot)
        .unwrap();
    let state = wait(&player, |s| s.live_scene);
    assert_eq!(state.playback_id, current.playback_id);
    assert!(!state.scheduled && !state.schedule_standalone);
    assert_eq!(state.schedule_pending, 0);
    assert_eq!(state.frame[0][0], 100);
    drop(manual);
    wait(&player, |s| !s.playing);
    Ok(())
}

#[test]
fn a_full_schedule_leaves_all_alert_slots_available_and_cancellation_preserves_manual_output()
-> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let held = player.play_scene(project(&[], 0), cue(30, 0).scene, vec![])?;
    let manual = wait(&player, |s| s.live_scene && s.elapsed_ms >= 100);
    let id = manual.playback_id;
    assert!(!player.schedule(id, vec![]));
    assert!(!player.schedule(id, vec![cue(60, 10), cue(120, 9)]));
    assert!(!player.schedule(id, vec![cue(70, 3_600_001)]));
    assert!(!player.schedule(id + 1, vec![cue(80, 10)]));
    assert_eq!(player.status().schedule_pending, 0);
    assert!(player.schedule(id, vec![cue(90, 3_600_000); 5000]));
    let scheduled = wait(&player, |s| s.scheduled);
    assert!(!player.schedule(id, vec![cue(110, 10)]));
    assert_eq!(scheduled.schedule_pending, 5000);
    assert!(held.active());
    let alerts = player.interrupts();
    assert!(alerts.interrupt_many_for(id, vec![cue(210, 10_000); 8]));
    let alert = wait(&player, |s| s.frame[0][0] == 210);
    assert!(!alert.scheduled);
    assert_eq!(alerts.status().unwrap().schedule_pending, 5000);
    player.cancel_schedule();
    assert_eq!(player.status().schedule_pending, 0);
    assert_eq!(player.status().event, alert.event);
    alerts.cancel_own();
    let resumed = wait(&player, |s| s.live_scene);
    assert!(resumed.elapsed_ms >= manual.elapsed_ms);
    assert_eq!(resumed.frame[0], [30, resumed.elapsed_ms as u8, 0]);
    assert!(held.active());
    Ok(())
}

#[test]
fn idle_schedule_uses_the_wall_and_releases_it_after_the_final_alert() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let output = VirtualOutput::default();
    assert!(
        player
            .play_schedule(project(&[], 0), vec![], vec![], None)
            .is_err()
    );
    player.play_schedule(
        project(&[], 0),
        vec![cue(80, 300)],
        vec![Box::new(output.clone())],
        None,
    )?;
    let current = wait(&player, |s| s.scheduled && s.sent > 0);
    assert_eq!(output.latest().unwrap().pixels[0][0], 40);
    assert!(
        player
            .play_schedule(project(&[], 0), vec![cue(90, 100)], vec![], None)
            .is_err()
    );
    assert!(player.schedule(current.playback_id, vec![cue(120, 200)]));
    wait(&player, |s| s.scheduled && s.frame[0][0] == 120);
    let idle = wait(&player, |s| !s.playing);
    assert_eq!(output.latest().unwrap().pixels, [[0; 3]; 2]);
    assert!(idle.event.is_none() && idle.error.is_none() && !idle.scheduled);
    assert!(!player.schedule(current.playback_id, vec![cue(100, 10)]));

    player.play_schedule(project(&[], 0), vec![cue(80, 3000)], vec![], None)?;
    wait(&player, |s| s.scheduled);
    assert!(player.interrupt(cue(200, 400)));
    wait(&player, |s| s.frame[0][0] == 200);
    player.cancel_schedule();
    thread::sleep(Duration::from_millis(70));
    assert_eq!(player.status().event.as_deref(), Some("Event 200"));
    assert_eq!(wait(&player, |s| !s.playing).schedule_pending, 0);
    Ok(())
}

#[test]
fn cue_accepted_at_the_last_playlist_boundary_drains_before_idle() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    player.play(project(&[10], 500), vec![])?;
    let id = wait(&player, |s| s.elapsed_ms > 0).playback_id;
    {
        let mut state = player.shared.state.lock().unwrap();
        assert_eq!(state.id, id);
        assert!(!state.standalone && !state.stopped);
        state
            .schedule
            .extend(ScheduleRun::from(vec![cue(140, 300)]).queue());
        thread::sleep(Duration::from_millis(550));
    }
    let last = wait(&player, |s| s.scheduled);
    assert_eq!(last.frame[0][0], 140);
    assert!(last.schedule_standalone);
    assert_eq!(wait(&player, |s| !s.playing).schedule_pending, 0);
    Ok(())
}

#[test]
fn invalid_scenes_are_skipped_and_reported_even_when_playback_was_idle() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let mut bad = cue(50, 100);
    bad.scene.layers[0].kind = "missing".into();
    player.play_schedule(
        project(&[], 0),
        vec![bad.clone(), cue(60, 200)],
        vec![],
        None,
    )?;
    let shown = wait(&player, |s| s.scheduled && s.frame[0][0] == 60);
    assert_eq!(shown.schedule_pending, 1);
    assert!(shown.error.unwrap().contains("missing"));
    assert!(
        wait(&player, |s| !s.playing)
            .error
            .unwrap()
            .contains("missing")
    );
    player.play(project(&[70], 5000), vec![])?;
    let id = player.status().playback_id;
    assert!(player.schedule(id, vec![bad]));
    let base = wait(&player, |s| s.error.is_some());
    assert!(base.playing && !base.scheduled && base.event.is_none());
    assert_eq!(base.schedule_pending, 0);
    Ok(())
}

#[test]
fn cancelling_an_insert_over_pause_keeps_the_active_alert_and_paused_position() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    player.play(project(&[10], 10_000), vec![])?;
    wait(&player, |s| s.elapsed_ms > 0);
    player.pause();
    let paused = wait(&player, |s| s.paused);
    assert!(player.schedule(paused.playback_id, vec![cue(65, 5000)]));
    wait(&player, |s| s.scheduled);
    assert!(player.interrupt(cue(230, 600)));
    wait(&player, |s| s.event.as_deref() == Some("Event 230"));
    player.cancel_schedule();
    wait(&player, |s| {
        s.event_elapsed_ms >= 300 && s.frame[0][0] == 230
    });
    let restored = wait(&player, |s| s.paused && s.event.is_none());
    assert_eq!(restored.elapsed_ms, paused.elapsed_ms);
    assert_eq!(restored.frame, paused.frame);
    Ok(())
}

#[test]
fn transport_changes_discard_the_active_schedule_and_all_following_cues() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    player.play(project(&[10, 20], 10_000), vec![])?;
    let id = player.status().playback_id;
    let cues = || vec![cue(70, 10_000), cue(80, 10_000)];
    for action in 0..4 {
        assert!(player.schedule(id, cues()));
        wait(&player, |s| s.scheduled);
        match action {
            0 => {
                player.pause();
                wait(&player, |s| s.paused);
                let paused = player.status();
                assert!(player.schedule(id, vec![cue(65, 200)]));
                wait(&player, |s| s.scheduled && !s.paused && s.frame[0][0] == 65);
                let restored = wait(&player, |s| s.paused && s.event.is_none());
                assert_eq!(restored.elapsed_ms, paused.elapsed_ms);
                assert_eq!(restored.frame, paused.frame);
                player.resume();
            }
            1 => {
                player.next();
                wait(&player, |s| s.index == 1);
            }
            2 => {
                player.seek(0, 1000);
                wait(&player, |s| s.index == 0 && s.elapsed_ms >= 1000);
            }
            _ => {
                player.stop();
                wait(&player, |s| !s.playing);
            }
        }
        let base = player.status();
        assert_eq!(base.schedule_pending, 0);
        assert!(!base.scheduled && base.event.is_none());
    }
    Ok(())
}
