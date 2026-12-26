use super::*;
mod once;
mod standalone;
mod take;

enum Gate {
    Clear(mpsc::Receiver<()>),
    Recall(mpsc::Receiver<()>),
    Clip(mpsc::Receiver<()>),
}

struct Recorder {
    events: mpsc::Sender<(u8, u64)>,
    gate: Option<Gate>,
    fail: bool,
}

fn recorder(gate: Option<Gate>) -> (Recorder, mpsc::Receiver<(u8, u64)>) {
    let (events, rx) = mpsc::channel();
    (
        Recorder {
            events,
            gate,
            fail: false,
        },
        rx,
    )
}

impl Output for Recorder {
    fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
        self.events.send((frame.pixels[0][0], 0)).unwrap();
        if frame.pixels[0][0] == 0
            && let Some(Gate::Clear(gate)) = &self.gate
        {
            gate.recv_timeout(Duration::from_secs(3)).unwrap();
        }
        Ok(())
    }
}

impl ClipOutput for Recorder {
    fn slot_exit_lead_ms(&self) -> u64 {
        550
    }

    fn send_after_slots(&mut self, frame: &WireFrame) -> Result<(), String> {
        self.events.send((frame.pixels[0][0], 1)).unwrap();
        Ok(())
    }

    fn supports_program(&self, program: &pixel_outputs::PanelProgram) -> bool {
        matches!(
            program,
            pixel_outputs::PanelProgram::Clock { .. } | pixel_outputs::PanelProgram::Rhythm { .. }
        )
    }

    fn send_program(&mut self, program: &pixel_outputs::PanelProgram) -> Result<(), String> {
        if let pixel_outputs::PanelProgram::Rhythm { levels, .. } = program {
            self.events.send((levels[0], u64::MAX - 2)).unwrap();
            return Ok(());
        }
        let pixel_outputs::PanelProgram::Clock { style, .. } = program else {
            panic!("unsupported program")
        };
        self.events.send((*style, u64::MAX - 1)).unwrap();
        Ok(())
    }

    fn fits_clip(&self, frames: &[(WireFrame, u16)]) -> bool {
        frames[0].0.pixels[0][0] != 109
    }
    fn supports_text(&self) -> bool {
        true
    }
    fn send_text(&mut self, text: &pixel_outputs::NativeText) -> Result<(), String> {
        self.events.send((text.foreground[0], u64::MAX)).unwrap();
        Ok(())
    }

    fn play_slots(&mut self, slots: &[u8]) -> Result<(), String> {
        self.events.send((slots[0], 0)).unwrap();
        if matches!(self.gate, Some(Gate::Recall(_)))
            && let Some(Gate::Recall(gate)) = self.gate.take()
        {
            gate.recv_timeout(Duration::from_secs(3)).unwrap();
        }
        Ok(())
    }

    fn send_clip(&mut self, frames: &[(WireFrame, u16)]) -> Result<(), String> {
        let duration = frames.iter().map(|(_, ticks)| u64::from(*ticks) * 10).sum();
        self.events
            .send((frames[0].0.pixels[0][0], duration))
            .unwrap();
        if matches!(self.gate, Some(Gate::Clip(_)))
            && let Some(Gate::Clip(gate)) = self.gate.take()
        {
            gate.recv_timeout(Duration::from_secs(3)).unwrap();
        }
        if self.fail {
            Err("missing ACK".into())
        } else {
            Ok(())
        }
    }
}

fn next(events: &mpsc::Receiver<(u8, u64)>) -> (u8, u64) {
    events.recv_timeout(Duration::from_secs(3)).unwrap()
}

#[test]
fn transition_keeps_live_clock_rendered_on_clip_output() -> Result<()> {
    let player = Playback::new(Arc::new(with_text()));
    let (output, rx) = recorder(None);
    let mut doc = project(&[80, 120], 5000);
    doc.playlist_mut().transition.style = pixel_core::TransitionStyle::Fade;
    doc.scenes.get_mut("scene-2").unwrap().layers = vec![Layer::new("test-clock", json!({}))];
    player.play_clips(doc, Box::new(output))?;
    assert_eq!(next(&rx), (40, 5000));
    player.next();
    assert_eq!(next(&rx), (40, 0));
    let frame = wait(&player, |s| s.index == 1 && s.elapsed_ms >= 500);
    assert!(!frame.native_program && frame.live_frames);
    assert_eq!(frame.frame[0], [88, 0, 0]);
    player.stop();
    Ok(())
}

#[test]
fn text_is_brightness_adjusted_and_seeks_use_sampled_pixels() -> Result<()> {
    let player = Playback::new(Arc::new(with_text()));
    let (output, rx) = recorder(None);
    let mut doc = project(&[80], 20000);
    doc.scenes.values_mut().next().unwrap().layers = vec![Layer::new("letters", json!({}))];
    let wall = doc.wall()?;
    let source = doc.scenes.values_mut().next().unwrap();
    for edit in [
        "opacity", "crop", "size", "flip", "rotation", "offset", "tempo", "layers",
    ] {
        let mut scene = source.clone();
        let layer = &mut scene.layers[0];
        match edit {
            "opacity" => layer.opacity = 50,
            "crop" => layer.crop[0] = 1,
            "size" => layer.size = Some((1, 1)),
            "flip" => layer.flip[0] = true,
            "rotation" => layer.angle = 90.,
            "offset" => layer.origin[0] = 1,
            "tempo" => layer.tempo = 200,
            _ => scene.layers.push(Layer::new("color", json!(70))),
        }
        assert!(
            wall.native_text(&scene.prepare(&with_text(), wall.size())?)
                .is_none(),
            "{edit}"
        );
    }
    player.play_clips(doc, Box::new(output))?;
    assert_eq!(next(&rx), (100, u64::MAX));
    wait(&player, |s| s.native_text && s.elapsed_ms > 0);
    player.seek(0, 17000);
    assert_eq!(next(&rx), (100, 3000));
    wait(&player, |s| !s.native_text && !s.uploading);
    player.stop();
    assert_eq!(next(&rx), (0, 0));
    Ok(())
}

fn with_text() -> Registry {
    struct Letters(pixel_outputs::NativeText);
    impl Source for Letters {
        fn paint(&self, _: u64, pixels: &mut [[u8; 4]]) {
            pixels.fill([200, 0, 0, 255]);
        }
        fn native_text(&self) -> Option<&pixel_outputs::NativeText> {
            Some(&self.0)
        }
    }
    let mut reg = registry();
    struct Clock;
    impl Source for Clock {
        fn paint(&self, _: u64, pixels: &mut [[u8; 4]]) {
            pixels.fill([88, 0, 0, 255]);
        }
        fn requires_live_input(&self) -> bool {
            true
        }
        fn panel_program(&self) -> Option<pixel_outputs::PanelProgram> {
            Some(pixel_outputs::PanelProgram::Clock {
                style: 3,
                hour24: true,
                date: false,
            })
        }
    }
    reg.add(Descriptor {
        id: "test-clock",
        title: "Clock",
        defaults: json!({}),
        fields: vec![],
        prepare: |_, _| Ok(Box::new(Clock)),
    })
    .unwrap();
    reg.add(Descriptor {
        id: "letters",
        title: "Text",
        defaults: json!({}),
        fields: vec![],
        prepare: |_, _| {
            Ok(Box::new(Letters(pixel_outputs::NativeText {
                tiles: vec![pixel_outputs::TextTile::Glyph([1; 16])],
                foreground: [200, 0, 0],
                effect: pixel_outputs::TextEffect::Left,
                speed: 80,
            })))
        },
    })
    .unwrap();
    reg
}

#[test]
fn live_minimum_and_playlist_sources_survive_native_frame_publication() -> Result<()> {
    struct Pass;
    impl Source for Pass {
        fn paint(&self, _: u64, pixels: &mut [[u8; 4]]) {
            pixels.fill([88, 0, 0, 255]);
        }
        fn requires_live_input(&self) -> bool {
            true
        }
        fn begin_cue(&mut self) -> Option<u64> {
            Some(4000)
        }
    }
    let mut reg = registry();
    reg.add_live(Descriptor {
        id: "pass",
        title: "Pass",
        defaults: json!({}),
        fields: vec![],
        prepare: |_, _| Ok(Box::new(Pass)),
    })?;
    let mut doc = project(&[80, 100], 300);
    doc.scenes.get_mut("scene-1").unwrap().layers = vec![Layer::new("pass", json!({}))];
    let player = Playback::new(Arc::new(reg));
    let (events, _rx) = mpsc::channel();
    player.play_clips(
        doc,
        Box::new(Recorder {
            events,
            gate: None,
            fail: false,
        }),
    )?;
    let s = wait(&player, |s| s.live_frames && s.elapsed_ms > 0);
    assert!(s.routes[0].last_write.is_some());
    assert_eq!(s.playlist_kinds.as_slice(), ["color", "pass"]);
    assert_eq!(s.duration_ms, 4000);
    assert_eq!(s.index, 0);
    player.stop();
    Ok(())
}

#[test]
fn clock_composite_streams_only_between_stored_runs() -> Result<()> {
    let player = Playback::new(Arc::new(with_text()));
    let (output, rx) = recorder(None);
    let mut doc = project(&[80, 100, 120], 250);
    doc.panels[0].brightness = 100;
    doc.playlist_mut().looped = true;
    doc.scenes
        .get_mut("scene-2")
        .unwrap()
        .layers
        .push(Layer::new("test-clock", json!({})));
    let plan = SlotPlan::mixed(vec![Some(3), None, Some(7)], vec![]).with_live_frames(vec![1]);
    player.play_slots(doc, Box::new(output), plan)?;
    assert_eq!(next(&rx), (3, 0));
    let s = wait(&player, |s| s.slots_active);
    assert!(s.can_align(0));
    assert!(!s.can_align(1) && !s.can_align(2));
    assert_eq!(next(&rx), (88, 1));
    let s = wait(&player, |s| s.live_frames && !s.uploading);
    assert!(!s.slots_active && !s.can_align(0));
    assert_eq!(next(&rx), (7, 0));
    let s = wait(&player, |s| s.slots_active && s.index == 2);
    assert!(s.can_align(0) && s.can_align(2) && !s.can_align(1));
    player.stop();
    wait(&player, |s| !s.playing);
    Ok(())
}

#[test]
fn quitting_during_successful_recall_does_not_clear_or_restart_the_panel() -> Result<()> {
    let mut player = Playback::new(Arc::new(with_text()));
    let mut doc = project(&[80], 2000);
    doc.playlist_mut().looped = true;
    let (release, gate) = mpsc::channel();
    let (output, rx) = recorder(Some(Gate::Recall(gate)));
    player.play_slots(doc, Box::new(output), SlotPlan::recall(vec![3]))?;
    assert_eq!(next(&rx), (3, 0));
    let shared = player.shared.clone();
    let handle = std::thread::spawn(move || player.shutdown(true));
    let pending = shared.state.lock().unwrap();
    let (pending, _) = shared
        .wake
        .wait_timeout_while(pending, Duration::from_secs(2), |s| !s.closing)
        .unwrap();
    assert!(pending.closing);
    drop(pending);
    release.send(())?;
    handle.join().unwrap();
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn live_rhythm_refreshes_only_changes_without_uploading_frames() -> Result<()> {
    use std::sync::atomic::{AtomicU8, Ordering};
    struct Bars(Arc<AtomicU8>);
    impl Source for Bars {
        fn paint(&self, _: u64, _: &mut [[u8; 4]]) {}
        fn requires_live_input(&self) -> bool {
            true
        }
        fn panel_program(&self) -> Option<pixel_outputs::PanelProgram> {
            Some(pixel_outputs::PanelProgram::Rhythm {
                style: 1,
                levels: [self.0.load(Ordering::Relaxed); 11],
            })
        }
    }
    let mut reg = registry();
    let level = Arc::new(AtomicU8::new(5));
    let feed = level.clone();
    reg.bind_live(
        Descriptor {
            id: "test-bars",
            title: "Bars",
            defaults: json!({}),
            fields: vec![],
            prepare: |_, _| unreachable!(),
        },
        move |_, _| Ok(Box::new(Bars(feed.clone()))),
    )?;
    let player = Playback::new(Arc::new(reg));
    let (output, rx) = recorder(None);
    let mut doc = project(&[80], 20000);
    doc.scenes.values_mut().next().unwrap().layers = vec![Layer::new("test-bars", json!({}))];
    let scene = doc.scenes.values().next().unwrap().clone();
    player.play_clips(doc, Box::new(output))?;
    assert_eq!(next(&rx), (5, u64::MAX - 2));
    wait(&player, |s| s.elapsed_ms > 180);
    assert!(rx.try_recv().is_err());
    level.store(14, Ordering::Relaxed);
    assert_eq!(next(&rx), (14, u64::MAX - 2));
    player.stop();
    assert_eq!(next(&rx), (0, 0));
    wait(&player, |s| !s.playing);
    let (output, rx) = recorder(None);
    let held = player.play_scene_clips(project(&[], 0), scene, Box::new(output))?;
    assert_eq!(next(&rx), (14, u64::MAX - 2));
    let live = wait(&player, |s| s.native_program && s.elapsed_ms >= 180);
    assert_eq!(live.source_kinds.as_slice(), ["test-bars"]);
    assert!(rx.try_recv().is_err());
    level.store(8, Ordering::Relaxed);
    assert_eq!(next(&rx), (8, u64::MAX - 2));
    assert!(player.interrupt(super::events::banner(120, Some(3), 150)));
    assert_eq!(next(&rx), (60, 150));
    assert_eq!(player.status().source_kinds.as_slice(), ["color"]);
    assert_eq!(next(&rx), (8, u64::MAX - 2));
    assert_eq!(player.status().source_kinds.as_slice(), ["test-bars"]);
    drop(held);
    assert_eq!(next(&rx), (0, 0));
    assert_eq!(wait(&player, |s| !s.playing).slot_writes, 0);
    Ok(())
}

#[test]
fn clock_interrupt_and_oversized_animation_resume_the_original_program() -> Result<()> {
    let player = Playback::new(Arc::new(with_text()));
    let (output, rx) = recorder(None);
    let mut doc = project(&[80], 20000);
    doc.scenes.values_mut().next().unwrap().layers = vec![Layer::new("test-clock", json!({}))];
    player.play_clips(doc, Box::new(output))?;
    assert_eq!(next(&rx), (3, u64::MAX - 1));
    wait(&player, |s| s.native_program && s.elapsed_ms > 0);
    let mut clock = super::events::banner(80, None, 150);
    clock.scene.layers = vec![Layer::new("test-clock", json!({}))];
    assert!(player.interrupt_many(vec![clock, super::events::banner(218, None, 160)]));
    assert_eq!(next(&rx), (3, u64::MAX - 1));
    assert_eq!(next(&rx), (109, 0));
    let takeover = wait(&player, |s| s.event.is_some() && !s.native_program);
    assert_eq!(takeover.source_kinds.as_slice(), ["color"]);
    let mut resumed = next(&rx);
    for _ in 0..5 {
        if resumed != (109, 0) {
            break;
        }
        resumed = next(&rx);
    }
    assert_eq!(resumed, (3, u64::MAX - 1));
    let restored = wait(&player, |s| s.event.is_none() && s.native_program);
    assert_eq!(restored.source_kinds.as_slice(), ["test-clock"]);
    player.pause();
    assert_eq!(next(&rx), (44, 10));
    player.resume();
    assert_eq!(next(&rx), (3, u64::MAX - 1));
    player.stop();
    assert_eq!(next(&rx), (0, 0));
    Ok(())
}

fn playing_loop() -> Result<(Playback, mpsc::Receiver<(u8, u64)>)> {
    let player = Playback::new(Arc::new(with_text()));
    let rx = start_loop(&player, SlotPlan::recall(vec![4, 7]))?;
    Ok((player, rx))
}

fn start_loop(player: &Playback, plan: SlotPlan) -> Result<mpsc::Receiver<(u8, u64)>> {
    let (output, rx) = recorder(None);
    let mut doc = project(&[80, 120], 750);
    doc.playlist_mut().looped = true;
    player.play_slots(doc, Box::new(output), plan)?;
    assert_eq!(next(&rx), (4, 0));
    Ok(rx)
}

#[test]
fn live_scene_returns_to_the_stored_loop_after_the_unsent_tail() -> Result<()> {
    let (player, rx) = playing_loop()?;
    let id = wait(&player, |s| s.slots_active && s.elapsed_ms >= 50).playback_id;
    let scene = Scene {
        name: "Live".into(),
        layers: vec![Layer::new("test-clock", json!({}))],
    };
    let live = player.show_live(id, scene).unwrap();
    assert_eq!(next(&rx), (3, u64::MAX - 1));
    let frozen = wait(&player, |s| s.live_scene && !s.uploading);
    assert!(player.interrupt(super::events::banner(200, None, 100)));
    assert_eq!(next(&rx), (100, 100));
    assert_eq!(next(&rx), (3, u64::MAX - 1));
    drop(live);
    assert_eq!(next(&rx), (40, (750 - frozen.elapsed_ms).div_ceil(10) * 10));
    assert_eq!(next(&rx), (7, 0));
    let back = wait(&player, |s| s.slots_active);
    assert!(!back.live_scene && back.event.is_none());
    assert_eq!(back.slot_writes, 0);
    player.stop();
    assert_eq!(next(&rx), (0, 0));
    Ok(())
}

#[test]
fn text_interrupt_recalls_original_slots_after_the_current_tail() -> Result<()> {
    let (player, rx) = playing_loop()?;
    wait(&player, |s| s.slots_active && s.elapsed_ms >= 50);
    assert!(player.interrupt(Interrupt {
        scene: Scene {
            name: "Message".into(),
            layers: vec![Layer::new("letters", json!({}))]
        },
        duration_ms: 150,
        slot: None
    }));
    assert_eq!(next(&rx), (100, u64::MAX));
    let held = wait(&player, |s| s.native_text && s.event.is_some());
    assert_eq!(next(&rx), (40, (750 - held.elapsed_ms).div_ceil(10) * 10));
    assert_eq!(next(&rx), (7, 0));
    let back = wait(&player, |s| s.slots_active);
    assert!(!back.native_text);
    assert_eq!(back.slot_writes, 0);
    player.stop();
    assert_eq!(next(&rx), (0, 0));
    Ok(())
}

#[test]
fn seek_during_upload_only_sends_latest_requested_tail() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let (release, gate) = mpsc::channel();
    let (output, rx) = recorder(Some(Gate::Clip(gate)));
    player.play_clips(project(&[80, 100, 120], 8000), Box::new(output))?;
    assert_eq!(next(&rx), (40, 8000));
    player.seek(1, 1000);
    player.seek(2, 3500);
    release.send(())?;
    assert_eq!(next(&rx), (60, 4500));
    let playing = wait(&player, |s| s.sent == 2 && !s.uploading);
    assert_eq!(playing.index, 2);
    assert!(playing.elapsed_ms >= 3500);
    player.seek(2, 5500);
    assert_eq!(next(&rx), (60, 2500));
    player.stop();
    assert_eq!(next(&rx), (0, 0));
    Ok(())
}

#[test]
fn preview_seek_does_not_prepare_an_earlier_broken_asset() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let mut doc = project(&[80, 100], 8000);
    doc.scenes.get_mut("scene-1").unwrap().layers[0].kind = "missing".into();
    player.preview_at(doc, 1, 3456)?;
    let shown = wait(&player, |s| s.elapsed_ms >= 3456);
    assert_eq!(shown.frame[0][0], 100);
    assert_eq!(shown.index, 1);
    Ok(())
}

#[test]
fn preview_seek_beyond_transition_skips_the_outgoing_decoder() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let mut doc = project(&[80, 100], 8000);
    doc.playlist_mut().transition.style = pixel_core::TransitionStyle::Wipe;
    doc.scenes.get_mut("scene-1").unwrap().layers[0].kind = "missing".into();
    player.preview_at(doc, 1, 3456)?;
    let shown = wait(&player, |s| s.elapsed_ms >= 3456);
    assert_eq!(shown.frame[0][0], 100);
    player.seek(1, 100);
    let stopped = wait(&player, |s| !s.playing);
    assert!(
        stopped
            .error
            .as_deref()
            .is_some_and(|s| s.contains("missing"))
    );
    Ok(())
}

#[test]
fn transfer_time_does_not_consume_the_cue_and_loop_restarts() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let (release, gate) = mpsc::channel();
    let (output, rx) = recorder(Some(Gate::Clip(gate)));
    let mut doc = project(&[80, 100], 150);
    doc.playlist_mut().looped = true;
    player.play_clips(doc, Box::new(output))?;
    assert_eq!(next(&rx), (40, 150));
    thread::sleep(Duration::from_millis(180));
    assert!(player.status().uploading);
    assert_eq!(player.status().elapsed_ms, 0);
    let at = Instant::now();
    release.send(())?;
    assert_eq!(next(&rx), (50, 150));
    assert!(at.elapsed() >= Duration::from_millis(145));
    assert_eq!(next(&rx), (40, 150));
    player.stop();
    wait(&player, |s| !s.playing);
    assert_eq!(next(&rx), (0, 0));
    Ok(())
}

#[test]
fn stop_during_transfer_drains_only_the_current_upload_and_black() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let (release, gate) = mpsc::channel();
    let (output, rx) = recorder(Some(Gate::Clip(gate)));
    player.play_clips(project(&[80, 100], 500), Box::new(output))?;
    assert_eq!(next(&rx), (40, 500));
    player.next();
    player.stop();
    release.send(())?;
    let stopped = wait(&player, |s| !s.playing);
    assert_eq!(stopped.sent, 1);
    assert!(stopped.source_kinds.is_empty());
    assert_eq!(next(&rx), (0, 0));
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn pause_sends_a_still_resume_sends_only_the_tail_and_next_skips() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let (output, rx) = recorder(None);
    player.play_clips(project(&[80, 100], 3000), Box::new(output))?;
    assert_eq!(next(&rx), (40, 3000));
    wait(&player, |s| s.elapsed_ms >= 50);
    player.pause();
    assert_eq!(next(&rx), (40, 10));
    let frozen = wait(&player, |s| s.paused && !s.uploading);
    player.resume();
    assert_eq!(
        next(&rx),
        (40, (3000 - frozen.elapsed_ms).div_ceil(10) * 10)
    );
    player.next();
    assert_eq!(next(&rx), (50, 3000));
    player.next();
    assert_eq!(next(&rx), (0, 0));
    assert_eq!(wait(&player, |s| !s.playing).sent, 4);
    Ok(())
}

#[test]
fn missing_ack_stops_without_advancing_or_claiming_success() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let (mut output, rx) = recorder(None);
    output.fail = true;
    player.play_clips(project(&[80, 100], 500), Box::new(output))?;
    let result = wait(&player, |s| !s.playing);
    assert_eq!(result.sent, 0);
    assert!(result.error.unwrap().contains("missing ACK"));
    assert_eq!(next(&rx), (40, 500));
    assert_eq!(next(&rx), (0, 0));
    Ok(())
}

#[test]
fn delayed_transfer_drops_expired_events_and_uses_temporary_output_without_slots() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let (release, gate) = mpsc::channel();
    let (output, rx) = recorder(Some(Gate::Clip(gate)));
    player.play_clips(project(&[80, 120], 8000), Box::new(output))?;
    assert_eq!(next(&rx), (40, 8000));
    assert!(player.interrupt(super::events::banner(200, None, 500)));
    player
        .shared
        .state
        .lock()
        .unwrap()
        .events
        .front_mut()
        .unwrap()
        .queued -= Duration::from_secs(31);
    release.send(())?;
    wait(&player, |s| s.elapsed_ms > 0);
    assert!(player.interrupt(super::events::banner(220, None, 500)));
    assert_eq!(next(&rx), (110, 500));
    player.next();
    assert_eq!(next(&rx), (60, 8000));
    player.stop();
    assert_eq!(next(&rx), (0, 0));
    Ok(())
}

#[test]
fn rejected_native_alert_is_recorded_as_a_failed_send() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let (mut output, rx) = recorder(None);
    output.fail = true;
    let mut doc = project(&[80, 120], 8000);
    doc.playlist_mut().looped = true;
    player.play_slots(doc, Box::new(output), SlotPlan::recall(vec![1, 2]))?;
    assert_eq!(next(&rx), (1, 0));
    let history = player.history();
    let sender = player
        .interrupts()
        .tracked(history.track("football", "goal"));
    assert!(sender.enqueue(
        player.status().playback_id,
        vec![super::events::banner(200, None, 1000)],
        5,
        Duration::MAX
    ));
    assert_eq!(next(&rx), (100, 1000));
    wait(&player, |s| !s.playing);
    assert_eq!(
        history.entries()[0].decision,
        crate::playback::history::Decision::Failed
    );
    Ok(())
}

#[test]
fn event_upload_drains_before_controls_and_failed_ack_never_restarts_slots() -> Result<()> {
    for fail in [true, false] {
        let player = Playback::new(Arc::new(registry()));
        let (release, gate) = mpsc::channel();
        let (mut output, rx) = recorder(Some(Gate::Clip(gate)));
        output.fail = fail;
        let mut doc = project(&[80, 120], 8000);
        doc.playlist_mut().looped = true;
        player.play_slots(doc, Box::new(output), SlotPlan::recall(vec![1, 2]))?;
        assert_eq!(next(&rx), (1, 0));
        assert!(player.interrupt_many(vec![
            super::events::banner(200, None, 1000),
            super::events::banner(220, None, 1000),
        ]));
        assert_eq!(next(&rx), (100, 1000));
        let uploading = player.status();
        assert!(uploading.uploading);
        assert_eq!(uploading.event.as_deref(), Some("Event 200"));
        player.seek(0, 1000);
        player.seek(1, 0);
        release.send(())?;
        if !fail {
            assert_eq!(next(&rx), (2, 0));
            player.stop();
        }
        assert_eq!(next(&rx), (0, 0));
        let stopped = wait(&player, |s| !s.playing);
        assert!(stopped.event.is_none());
        if fail {
            assert_eq!(stopped.sent, 0);
            assert!(stopped.error.unwrap().contains("missing ACK"));
        }
        assert!(rx.try_recv().is_err());
    }
    Ok(())
}
