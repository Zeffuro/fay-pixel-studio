use super::*;

pub(super) fn banner(color: u8, slot: Option<u8>, duration_ms: u64) -> Interrupt {
    Interrupt {
        scene: Scene {
            name: format!("Event {color}"),
            layers: vec![Layer::new("color", json!(color))],
        },
        duration_ms,
        slot,
    }
}

#[test]
fn a_static_alert_reports_the_completed_write_before_it_ends() -> Result<()> {
    struct Slow;
    impl Output for Slow {
        fn send(&mut self, _: &WireFrame) -> Result<(), String> {
            thread::sleep(Duration::from_millis(80));
            Ok(())
        }
    }
    let mut sources = registry();
    sources.bind_private("still", |_, (w, h)| {
        let pixels = vec![[200, 0, 0, 255]; (w * h) as usize];
        Ok(Box::new(pixel_core::StillImage(pixels)))
    })?;
    let player = Playback::new(Arc::new(sources));
    let mut cue = banner(200, None, 5000);
    cue.scene.layers[0].kind = "still".into();
    let alert = player
        .interrupts()
        .idle_alert(0, vec![cue], Duration::MAX)
        .unwrap();
    player.play_idle_alert(project(&[], 0), alert, vec![Box::new(Slow)], None)?;
    let status = wait(&player, |s| s.event.is_some() && s.sent > 0);
    assert_eq!(status.routes[0].sent, 1);
    assert!(status.routes[0].last_write.is_some());
    player.stop();
    Ok(())
}

#[test]
fn expired_failed_intro_drops_its_message_on_idle_and_active_outputs() -> Result<()> {
    let ttl = Duration::from_millis(350);
    for idle in [true, false] {
        let mut sources = registry();
        sources.bind_private("slow-broken", move |_, _| {
            thread::sleep(ttl + Duration::from_millis(25));
            anyhow::bail!("Failed intro")
        })?;
        let player = Playback::new(Arc::new(sources));
        let feed = player.interrupts();
        let mut intro = banner(1, None, 1000);
        intro.scene.layers[0].kind = "slow-broken".into();
        let steps = vec![intro, banner(2, None, 5000)];
        if idle {
            let output = VirtualOutput::default();
            let alert = feed.idle_alert(0, steps, ttl).unwrap();
            player.play_idle_alert(project(&[], 0), alert, vec![Box::new(output.clone())], None)?;
            let done = wait(&player, |s| !s.playing || s.event.is_some());
            assert!(!done.playing && done.error.unwrap().contains("Failed intro"));
            assert!(output.latest().is_none());
        } else {
            player.play(project(&[80], 10_000), vec![])?;
            let id = wait(&player, |s| s.frame[0][0] == 80).playback_id;
            assert!(feed.enqueue(id, steps, 5, ttl));
            let resumed = wait(&player, |s| s.error.is_some());
            assert!(resumed.event.is_none() && resumed.error.unwrap().contains("Failed intro"));
            assert_eq!(resumed.frame[0][0], 80);
        }
    }
    Ok(())
}

#[test]
fn idle_stream_keeps_an_untouched_panel_unchanged_but_clears_after_a_send() -> Result<()> {
    let (entered, start) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let gate = Mutex::new(gate);
    let mut sources = registry();
    sources.bind_private("blocked", move |_, _| {
        entered.send(())?;
        gate.lock().unwrap().recv_timeout(Duration::from_secs(3))?;
        Ok(Box::new(Color(60)))
    })?;
    let player = Playback::new(Arc::new(sources));
    let feed = player.interrupts();
    for cancel_before_send in [true, false] {
        let output = VirtualOutput::default();
        let mut intro = banner(60, None, 5000);
        intro.scene.layers[0].kind = "blocked".into();
        let steps = vec![intro, banner(2, None, 5000)];
        let alert = feed
            .idle_alert(player.status().playback_id, steps, Duration::from_secs(10))
            .unwrap();
        player.play_idle_alert(project(&[], 0), alert, vec![Box::new(output.clone())], None)?;
        start.recv_timeout(Duration::from_secs(3))?;
        if cancel_before_send {
            feed.cancel_own();
            release.send(())?;
        } else {
            release.send(())?;
            wait(&player, |_| {
                output
                    .latest()
                    .is_some_and(|frame| frame.pixels[0][0] == 30)
            });
            feed.cancel_own();
        }
        let done = wait(&player, |s| !s.playing);
        assert!(done.error.is_none());
        if cancel_before_send {
            assert!(output.latest().is_none());
        } else {
            assert_eq!(output.latest().unwrap().pixels, [[0; 3]; 2]);
        }
    }
    Ok(())
}

#[test]
fn once_visible_an_intro_keeps_the_rest_of_its_batch_past_expiration() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let history = player.history();
    let feed = player.interrupts().tracked(history.track("Twitch", "chat"));
    let batch = feed
        .idle_alert(
            0,
            vec![banner(1, None, 500), banner(2, None, 5000)],
            Duration::from_millis(350),
        )
        .unwrap();
    player.play_idle_alert(project(&[], 0), batch, vec![], None)?;
    let intro = wait(&player, |s| s.event.as_deref() == Some("Event 1"));
    assert_eq!(intro.event_origin.unwrap().source, "Twitch");
    assert_eq!(intro.queued_alerts, 0);
    history.clear();
    let message = wait(&player, |s| s.event.as_deref() == Some("Event 2"));
    assert_eq!(message.event_origin, intro.event_origin);
    assert_eq!(message.queued_alerts, 0);
    Ok(())
}

#[test]
fn goal_precedes_remaining_lineup_cards_and_returns_to_the_live_scene() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let _held = player.play_scene(project(&[], 0), banner(80, None, 0).scene, vec![])?;
    let id = wait(&player, |s| s.live_scene).playback_id;
    let feed = player
        .interrupts()
        .tracked(player.history().track("football", "goal"));
    assert!(
        feed.enqueue_cards(
            id,
            (1..=8)
                .map(|i| banner(i, None, if i == 1 { 350 } else { 130 }))
                .collect()
        )
    );
    wait(&player, |s| s.event.as_deref() == Some("Event 1"));
    assert!(feed.interrupt_many_for(id, vec![banner(10, None, 150), banner(11, None, 150)]));
    for i in [10, 11, 2, 3, 4, 5, 6, 7, 8] {
        let name = format!("Event {i}");
        let frame = wait(&player, |s| s.event.as_ref() == Some(&name));
        assert_eq!(frame.event_origin.unwrap().source, "football");
    }
    assert!(wait(&player, |s| s.live_scene).event_origin.is_none());
    Ok(())
}

#[test]
fn final_report_yields_between_cards_after_the_entire_goal_and_final_batch() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    player.play(project(&[80], 10_000), vec![])?;
    let id = wait(&player, |s| s.playing).playback_id;
    let feed = player.interrupts();
    let other = player.interrupts();
    let report = (10..=18).map(|i| banner(i, None, 100)).collect();
    assert!(feed.enqueue_with_report(
        id,
        vec![banner(1, None, 450), banner(2, None, 125)],
        7,
        Duration::from_millis(350),
        report,
    ));
    wait(&player, |s| s.event.as_deref() == Some("Event 1"));
    assert!(other.enqueue(id, vec![banner(3, None, 125)], 10, Duration::from_secs(5)));
    for i in [2, 3, 10] {
        let name = format!("Event {i}");
        wait(&player, |s| s.event.as_ref() == Some(&name));
    }
    assert!(other.interrupt_many_for(id, vec![banner(4, None, 125)]));
    for i in [4, 11, 12, 13, 14, 15, 16, 17, 18] {
        let name = format!("Event {i}");
        wait(&player, |s| s.event.as_ref() == Some(&name));
    }
    wait(&player, |s| s.event.is_none() && s.frame[0][0] == 80);
    Ok(())
}

#[test]
fn expired_or_failed_final_never_starts_its_report() -> Result<()> {
    let mut sources = registry();
    sources.bind_private("slow", |_, _| {
        thread::sleep(Duration::from_millis(150));
        Ok(Box::new(Color(1)))
    })?;
    let player = Playback::new(Arc::new(sources));
    player.play(project(&[80], 10_000), vec![])?;
    let id = wait(&player, |s| s.playing).playback_id;
    let feed = player.interrupts();
    for (kind, ttl) in [("slow", 75), ("missing", 5000)] {
        let mut end = banner(1, None, 150);
        end.scene.layers[0].kind = kind.into();
        assert!(feed.enqueue_with_report(
            id,
            vec![end],
            7,
            Duration::from_millis(ttl),
            vec![banner(2, None, 5000)],
        ));
        assert!(feed.enqueue(id, vec![banner(3, None, 100)], 0, Duration::from_secs(5)));
        wait(&player, |s| s.event.as_deref() == Some("Event 3"));
        let after = wait(&player, |s| s.event.as_deref() != Some("Event 3"));
        assert!(after.event.is_none());
    }
    Ok(())
}

#[test]
fn priorities_order_waiting_alerts_without_splitting_an_intro_or_reordering_ties() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let _held = player.play_scene(project(&[], 0), banner(80, None, 0).scene, vec![])?;
    let id = wait(&player, |s| s.live_scene).playback_id;
    let football = player.interrupts();
    let stream = player.interrupts();
    let ttl = Duration::from_secs(30);
    assert!(football.enqueue(id, vec![banner(1, None, 450), banner(2, None, 240)], 7, ttl));
    wait(&player, |s| s.event.as_deref() == Some("Event 1"));
    assert!(stream.enqueue(id, vec![banner(3, None, 150)], 2, ttl));
    assert!(football.enqueue(id, vec![banner(4, None, 150)], 7, ttl));
    assert!(stream.enqueue(id, vec![banner(5, None, 150)], 10, ttl));
    assert!(stream.enqueue(id, vec![banner(6, None, 150)], 7, ttl));
    assert!(stream.enqueue(
        id,
        vec![banner(7, None, 5000)],
        8,
        Duration::from_millis(10)
    ));
    for color in [2, 5, 4, 6, 3] {
        let name = format!("Event {color}");
        let status = wait(&player, |s| s.event.as_ref() == Some(&name));
        assert_eq!(status.playback_id, id);
    }
    wait(&player, |s| s.live_scene);
    Ok(())
}

#[test]
fn indefinite_match_holds_cannot_block_a_ready_batch_or_leave_half_an_intro() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let _scene = player.play_scene(project(&[], 0), banner(80, None, 0).scene, vec![])?;
    let id = wait(&player, |s| s.live_scene).playback_id;
    let stream = player.interrupts();
    stream.hold_pending(true);
    for i in [1, 3, 5, 7] {
        assert!(stream.enqueue(
            id,
            vec![banner(i, None, 120), banner(i + 1, None, 120)],
            10,
            Duration::MAX
        ));
    }
    assert_eq!(player.status().queued_alerts, 4);
    assert!(!stream.enqueue(id, vec![banner(9, None, 120)], 10, Duration::MAX));
    let ready = player.interrupts();
    assert!(ready.enqueue(id, vec![banner(10, None, 120)], 1, Duration::from_secs(30)));
    wait(&player, |s| s.event.as_deref() == Some("Event 10"));
    stream.hold_pending(false);
    for i in 1..=6 {
        let name = format!("Event {i}");
        wait(&player, |s| s.event.as_ref() == Some(&name));
    }
    wait(&player, |s| s.live_scene);
    Ok(())
}

#[test]
fn match_hold_and_rule_disable_recheck_waiting_batches() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let _held = player.play_scene(project(&[], 0), banner(80, None, 0).scene, vec![])?;
    let id = wait(&player, |s| s.live_scene).playback_id;
    let stream = player.interrupts();
    let other = player.interrupts();
    let ttl = Duration::from_secs(30);
    stream.hold_pending(true);
    assert!(stream.enqueue(id, vec![banner(3, None, 5000)], 10, ttl));
    assert!(other.enqueue(id, vec![banner(4, None, 180), banner(5, None, 180)], 7, ttl));
    wait(&player, |s| s.event.as_deref() == Some("Event 4"));
    stream.hold_pending(false);
    wait(&player, |s| s.event.as_deref() == Some("Event 5"));
    wait(&player, |s| s.event.as_deref() == Some("Event 3"));
    assert!(other.enqueue(id, vec![banner(6, None, 5000)], 5, ttl));
    other.clear_pending();
    stream.cancel_own();
    wait(&player, |s| s.live_scene);
    Ok(())
}

#[test]
fn idle_scene_uses_only_the_wall_until_its_handle_is_dropped() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let output = VirtualOutput::default();
    let mut scene = banner(80, None, 0).scene;
    scene.layers.push(Layer {
        visible: false,
        ..Layer::new("hidden", json!({}))
    });
    scene.layers.push(Layer {
        opacity: 0,
        ..Layer::new("transparent", json!({}))
    });
    let mut held = player.play_scene(project(&[], 0), scene, vec![Box::new(output.clone())])?;
    let initial = wait(&player, |s| {
        s.live_scene && s.elapsed_ms >= 50 && s.sent > 0
    });
    assert_eq!(initial.source_kinds.as_slice(), ["color"]);
    assert_eq!(initial.duration_ms, 0);
    assert_eq!(initial.frame[0], [80, initial.elapsed_ms as u8, 0]);
    assert_eq!(output.latest().unwrap().pixels[0][0], 40);
    assert!(
        player
            .play_scene(project(&[], 0), banner(90, None, 0).scene, vec![])
            .is_err()
    );
    assert!(held.active());
    let mut alert = banner(120, None, 10_000);
    alert.scene.layers[0].visible = false;
    let alerts = player.interrupts();
    assert!(alerts.interrupt_many_for(initial.playback_id, vec![alert]));
    let alert = wait(&player, |s| !s.live_scene && s.event.is_some());
    assert!(alert.source_kinds.is_empty());
    assert_eq!(alert.frame[0], [0; 3]);
    held.update(banner(180, None, 0).scene);
    assert!(player.status().source_kinds.is_empty());
    alerts.cancel_own();
    let resumed = wait(&player, |s| s.live_scene && s.frame[0][0] == 180);
    assert_eq!(resumed.playback_id, initial.playback_id);
    assert_eq!(resumed.source_kinds.as_slice(), ["color"]);
    drop(held);
    let stopped = wait(&player, |s| !s.playing);
    assert!(stopped.source_kinds.is_empty() && stopped.error.is_none());
    assert_eq!(output.latest().unwrap().pixels, [[0; 3]; 2]);
    Ok(())
}

#[test]
fn standalone_preview_handles_controls_errors_and_replacement() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let scene = || banner(120, None, 0).scene;
    for action in 0..5 {
        let mut held = player.play_scene(project(&[20], 10), scene(), vec![])?;
        let initial = wait(&player, |s| s.live_scene && s.elapsed_ms > 50);
        assert_eq!(initial.frame[0][0], 120);
        match action {
            0 => player.pause(),
            1 => player.seek(0, 0),
            2 => player.next(),
            3 => {
                let mut bad = scene();
                bad.layers[0].kind = "unavailable".into();
                held.update(bad);
            }
            _ => {
                player.play(project(&[20], 10_000), vec![])?;
                assert!(!held.active());
                held.update(scene());
                let current = wait(&player, |s| s.frame[0][0] == 20);
                assert_ne!(current.playback_id, initial.playback_id);
                player.stop();
            }
        }
        let stopped = wait(&player, |s| !s.playing);
        assert!(!held.active() && stopped.source_kinds.is_empty());
        assert_eq!(
            stopped
                .error
                .as_deref()
                .is_some_and(|s| s.contains("unavailable")),
            action == 3
        );
    }
    Ok(())
}

#[test]
fn interrupted_preview_restores_visible_kinds_and_clears_them_on_next_cue() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let mut doc = project(&[80, 120], 10_000);
    doc.scenes.get_mut("scene-2").unwrap().layers[0].opacity = 0;
    player.play(doc, vec![])?;
    let before = wait(&player, |s| s.frame[0][0] == 80);
    assert_eq!(before.source_kinds.as_slice(), ["color"]);
    let mut alert = banner(180, None, 10_000);
    alert.scene.layers.clear();
    assert!(player.interrupt(alert));
    assert!(wait(&player, |s| s.event.is_some()).source_kinds.is_empty());
    player.cancel_interrupts();
    assert_eq!(
        wait(&player, |s| s.event.is_none()).source_kinds.as_slice(),
        ["color"]
    );
    player.next();
    assert!(wait(&player, |s| s.index == 1).source_kinds.is_empty());
    Ok(())
}

#[test]
fn temporary_scene_yields_to_alerts_and_restores_the_original_wall() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let output = VirtualOutput::default();
    player.play(project(&[80], 10_000), vec![Box::new(output.clone())])?;
    let id = wait(&player, |s| s.elapsed_ms > 0).playback_id;
    let displayed = |value| output.latest().is_some_and(|f| f.pixels[0][0] == value);
    let mut scene = player.show_live(id, banner(200, None, 0).scene).unwrap();
    let frozen = wait(&player, |s| s.live_scene && displayed(100));
    assert!(player.show_live(id, banner(220, None, 0).scene).is_none());
    let alerts = player.interrupts();
    assert!(alerts.interrupt_many_for(id, vec![banner(160, None, 10_000)]));
    wait(&player, |s| !s.live_scene && displayed(80));
    scene.update(banner(180, None, 0).scene);
    assert!(scene.active());
    alerts.cancel_own();
    let resumed = wait(&player, |s| s.live_scene && displayed(90));
    assert_eq!(resumed.elapsed_ms, frozen.elapsed_ms);
    assert!(alerts.interrupt_many_for(id, vec![banner(220, None, 10_000)]));
    wait(&player, |s| !s.live_scene && displayed(110));
    drop(scene);
    assert_eq!(player.status().event.as_deref(), Some("Event 220"));
    alerts.cancel_own();
    let back = wait(&player, |s| s.event.is_none() && displayed(40));
    assert!(!back.live_scene);
    assert_eq!(back.playback_id, id);
    Ok(())
}

#[test]
fn controls_and_failures_revoke_live_handles_without_restarting_previous_output() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let scene = || banner(200, None, 0).scene;
    assert!(player.show_live(0, scene()).is_none());
    player.play(project(&[80, 120], 10_000), vec![])?;
    let id = player.status().playback_id;
    let mut bad = scene();
    bad.layers[0].kind = "missing".into();
    let invalid = player.show_live(id, bad).unwrap();
    wait(&player, |s| s.error.is_some() && s.playing);
    assert!(!invalid.active());
    for action in 0..5 {
        let mut handle = player.show_live(id, scene()).unwrap();
        wait(&player, |s| s.live_scene);
        match action {
            0 => {
                player.pause();
                wait(&player, |s| s.paused && !s.live_scene);
                assert!(player.show_live(id, scene()).is_none());
                player.resume();
            }
            1 => {
                player.next();
                wait(&player, |s| s.index == 1 && !s.live_scene);
            }
            2 => {
                player.seek(0, 1000);
                wait(&player, |s| s.index == 0 && !s.live_scene);
            }
            3 => player.cancel_interrupts(),
            _ => {
                player.play(project(&[120], 10_000), vec![])?;
                assert!(player.show_live(id, scene()).is_none());
            }
        }
        assert!(!handle.active());
        let current = player
            .show_live(player.status().playback_id, banner(160, None, 0).scene)
            .unwrap();
        handle.update(scene());
        drop(handle);
        wait(&player, |s| s.live_scene && s.frame[0][0] == 160);
        assert!(current.active());
        if action == 4 {
            player.stop();
            assert!(!current.active());
            wait(&player, |s| !s.playing && !s.live_scene);
        }
    }
    Ok(())
}

#[test]
fn cancelling_one_plugin_preserves_other_sources() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    player.preview_at(project(&[80], 10_000), 0, 1000)?;
    let id = wait(&player, |s| s.playing).playback_id;
    let feed = player.interrupts();
    assert!(feed.interrupt_many_for(id, vec![banner(200, None, 9000), banner(201, None, 9000)]));
    wait(&player, |s| s.event.is_some());
    assert!(player.interrupt(banner(220, None, 500)));
    feed.clone().cancel_own();
    let shown = wait(&player, |s| s.event.as_deref() == Some("Event 220"));
    assert_eq!(shown.frame[0][0], 220);
    Ok(())
}

#[test]
fn cancelling_an_alert_batch_resumes_the_same_show_without_the_score_card() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    player.preview_at(project(&[80, 120], 10_000), 1, 2000)?;
    let before = wait(&player, |s| s.elapsed_ms >= 2000);
    assert!(player.interrupt_many(vec![banner(200, None, 9000), banner(201, None, 9000)]));
    wait(&player, |s| s.event.is_some());
    player.cancel_interrupts();
    let after = wait(&player, |s| {
        s.event.is_none() && s.elapsed_ms > before.elapsed_ms
    });
    assert_eq!(after.playback_id, before.playback_id);
    assert_eq!(after.frame[0][0], 120);
    Ok(())
}

#[test]
fn live_wall_shows_event_then_resumes_the_frozen_cue() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let outputs = [VirtualOutput::default(), VirtualOutput::default()];
    let mut doc = project(&[80, 120], 10_000);
    doc.panels.push(Panel::new("two", 1, 1, 2));
    player.play(
        doc,
        outputs
            .iter()
            .map(|o| Box::new(o.clone()) as Box<dyn Output>)
            .collect(),
    )?;
    let playing = wait(&player, |s| s.elapsed_ms >= 50);
    assert!(player.interrupt_many_for(playing.playback_id, vec![banner(200, None, 300)]));
    let shown = wait(&player, |s| s.event.is_some());
    assert_eq!(shown.event.as_deref(), Some("Event 200"));
    assert_eq!(shown.scene, "Color 80");
    assert_eq!(shown.frame[0][0], 200);
    wait(&player, |_| {
        outputs
            .iter()
            .all(|o| o.latest().is_some_and(|f| f.pixels[0][0] == 100))
    });
    thread::sleep(Duration::from_millis(70));
    assert_eq!(player.status().elapsed_ms, shown.elapsed_ms);
    let resumed = wait(&player, |s| {
        s.event.is_none() && s.elapsed_ms > shown.elapsed_ms
    });
    assert_eq!(resumed.frame[0][0], 80);
    assert!(resumed.elapsed_ms - shown.elapsed_ms < 200);
    wait(&player, |_| {
        outputs
            .iter()
            .all(|o| o.latest().is_some_and(|f| f.pixels[0][0] == 40))
    });
    Ok(())
}

#[test]
fn preview_pause_seek_switch_and_stop_discard_active_and_queued_events() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let event = || banner(200, None, 9000);
    assert!(!player.interrupt(event()));
    player.preview_at(project(&[80, 120], 10_000), 0, 500)?;
    let id = player.status().playback_id;
    for action in 0..3 {
        assert!(player.interrupt_many(vec![event(), banner(220, None, 9000)]));
        wait(&player, |s| s.event.as_deref() == Some("Event 200"));
        match action {
            0 => {
                player.pause();
                let paused = wait(&player, |s| s.paused && s.event.is_none());
                assert_eq!(paused.frame[0][0], 80);
                assert!(!player.interrupt(event()));
                player.resume();
                wait(&player, |s| !s.paused && s.elapsed_ms > paused.elapsed_ms);
            }
            1 => {
                player.seek(1, 3210);
                let sought = wait(&player, |s| s.index == 1 && s.event.is_none());
                assert!(sought.elapsed_ms >= 3210);
                assert_eq!(sought.frame[0][0], 120);
            }
            _ => {
                player.play(project(&[140], 10_000), vec![])?;
                assert!(!player.interrupt_many_for(id, vec![event()]));
                wait(&player, |s| s.frame[0][0] == 140 && s.elapsed_ms > 0);
            }
        }
    }
    assert!(player.interrupt(event()));
    wait(&player, |s| s.event.is_some());
    player.stop();
    assert!(!player.interrupt(event()));
    let stopped = wait(&player, |s| !s.playing);
    assert!(stopped.event.is_none());
    assert_eq!(stopped.frame[0], [0; 3]);
    Ok(())
}

#[test]
fn queue_limits_are_atomic_and_a_bad_event_cannot_stop_the_show() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    player.play(project(&[40, 100], 10_000), vec![])?;
    assert!(!player.interrupt_many(vec![]));
    assert!(!player.interrupt_many(vec![banner(200, None, 9000), banner(202, None, 0)]));
    assert!(!player.interrupt(banner(200, None, 10_001)));
    let mut bad = banner(200, None, 500);
    bad.scene.layers[0].kind = "missing".into();
    assert!(player.interrupt(bad));
    let error = wait(&player, |s| s.error.is_some());
    assert!(error.playing);
    assert!(error.error.unwrap().contains("missing"));
    assert!(player.interrupt(banner(202, None, 9000)));
    wait(&player, |s| s.event.is_some());
    assert!(player.interrupt_many(vec![banner(204, None, 500); 7]));
    assert!(!player.interrupt_many(vec![banner(206, None, 500); 2]));
    assert!(player.interrupt(banner(208, None, 500)));
    assert!(!player.interrupt(banner(210, None, 500)));
    player.next();
    wait(&player, |s| s.index == 1 && s.event.is_none());
    Ok(())
}
