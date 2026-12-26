use super::events::banner;
use super::*;

#[derive(Debug, PartialEq)]
enum Event {
    Store(u8),
    Play(Vec<u8>),
    Tail(u64),
    Clear,
}

use Event::*;

#[test]
fn slot_handoff_only_targets_known_live_frames() {
    let plan = SlotPlan::mixed(
        vec![None, Some(3), Some(5), None, Some(1), None, Some(2)],
        vec![],
    )
    .with_live_frames(vec![5, 0, 2]);
    for i in 0..7 {
        assert_eq!(plan.exits_to_live(i, false), i == 4);
        assert_eq!(plan.exits_to_live(i, true), i == 4 || i == 6);
    }
}

struct Memory {
    events: mpsc::Sender<Event>,
    store_ack: Option<mpsc::Receiver<()>>,
    delay: Duration,
    invalid: Option<u8>,
    failed: Option<u8>,
}

impl Output for Memory {
    fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
        assert!(frame.pixels.iter().all(|rgb| *rgb == [0; 3]));
        self.events.send(Clear).unwrap();
        Ok(())
    }
}

impl ClipOutput for Memory {
    fn slot_clock(&self) -> pixel_outputs::SlotClock {
        if self.delay.is_zero() {
            pixel_outputs::SlotClock::Accepted
        } else {
            pixel_outputs::SlotClock::Starting {
                at: Instant::now() + self.delay,
            }
        }
    }

    fn send_clip(&mut self, frames: &[(WireFrame, u16)]) -> Result<(), String> {
        let ms = frames.iter().map(|(_, ticks)| u64::from(*ticks) * 10).sum();
        self.events.send(Tail(ms)).unwrap();
        Ok(())
    }

    fn validate_slot(&self, slot: u8, _: &[(WireFrame, u16)]) -> Result<(), String> {
        if self.invalid == Some(slot) {
            Err("oversized".into())
        } else {
            Ok(())
        }
    }

    fn store_clip(&mut self, slot: u8, _: &[(WireFrame, u16)]) -> Result<(), String> {
        self.events.send(Store(slot)).unwrap();
        if let Some(ack) = self.store_ack.take() {
            ack.recv_timeout(Duration::from_secs(3)).unwrap();
        }
        if self.failed == Some(slot) {
            Err("write failed".into())
        } else {
            Ok(())
        }
    }

    fn play_slots(&mut self, slots: &[u8]) -> Result<(), String> {
        self.events.send(Play(slots.to_vec())).unwrap();
        Ok(())
    }
}

fn fixture() -> (Playback, Project, Box<Memory>, mpsc::Receiver<Event>) {
    let player = Playback::new(Arc::new(registry()));
    let mut doc = project(&[80, 100, 120], 180);
    doc.playlist_mut().looped = true;
    let (events, rx) = mpsc::channel();
    (
        player,
        doc,
        Box::new(Memory {
            events,
            store_ack: None,
            delay: Duration::ZERO,
            invalid: None,
            failed: None,
        }),
        rx,
    )
}

fn next(rx: &mpsc::Receiver<Event>) -> Event {
    rx.recv_timeout(Duration::from_secs(3)).unwrap()
}

#[test]
fn long_order_advances_to_the_next_bank_and_wraps_without_writing() -> Result<()> {
    let (player, mut doc, output, rx) = fixture();
    doc.playlist_mut().items = doc
        .playlist()
        .items
        .iter()
        .cycle()
        .take(12)
        .cloned()
        .collect();
    player.play_slots(doc, output, SlotPlan::sync([1, 2, 3].repeat(4), vec![]))?;
    assert_eq!(next(&rx), Play(vec![1, 2, 3, 1, 2, 3, 1, 2, 3, 1]));
    let s = wait(&player, |s| s.slots_active);
    assert_eq!(s.slot_count, 3);
    assert!(!player.align_slots(s.playback_id, 10));
    assert!(player.align_slots(s.playback_id, 9));
    assert_eq!(next(&rx), Play(vec![2, 3, 1, 2, 3, 1, 2, 3, 1, 2]));
    let s = wait(&player, |s| s.slot_head == 10 && !s.uploading);
    assert!(s.can_align(0) && !s.can_align(8));
    let _ = wait(&player, |s| s.index == 0);
    assert!(rx.try_recv().is_err());
    player.stop();
    assert_eq!(next(&rx), Clear);
    Ok(())
}

#[test]
fn mixed_run_stops_before_dynamic_cues_then_restarts_without_reuploading() -> Result<()> {
    let (player, doc, output, rx) = fixture();
    player.play_slots(
        doc,
        output,
        SlotPlan::mixed(vec![Some(3), Some(8), None], vec![]),
    )?;
    assert_eq!(next(&rx), Play(vec![3, 8]));
    let s = wait(&player, |s| s.slots_active);
    assert_eq!(s.slot_count, 2);
    assert!(!player.align_slots(s.playback_id, 2));
    assert_eq!(next(&rx), Tail(180));
    assert_eq!(next(&rx), Play(vec![3, 8]));
    player.stop();
    Ok(())
}

#[test]
fn delayed_slot_start_holds_the_previous_frame_once_and_stop_wakes_it() -> Result<()> {
    let (player, mut doc, mut output, rx) = fixture();
    for cue in &mut doc.playlist_mut().items {
        cue.duration_ms = 300;
    }
    output.delay = Duration::from_millis(200);
    player.play_slots(doc, output, SlotPlan::recall(vec![5, 6, 7]))?;
    assert_eq!(next(&rx), Play(vec![5, 6, 7]));
    let pending = wait(&player, |s| s.starting_slot);
    assert!(pending.slots_confirmed && pending.frame[0] == [0; 3]);
    assert_eq!(pending.pending_frame.unwrap().pixels[0][0], 80);
    assert!(!player.align_slots(pending.playback_id, 2));
    let mut invalid = banner(10, None, 100);
    invalid.scene.layers[0].kind = "missing".into();
    let before = Instant::now();
    assert!(player.interrupt(invalid));
    let start = wait(&player, |s| !s.starting_slot && s.frame[0][0] == 80);
    assert!(before.elapsed() >= Duration::from_millis(100));
    assert!(start.error.is_some());
    assert!(start.elapsed_ms < 100);
    assert!(start.pending_frame.is_none());
    wait(&player, |s| s.index == 1 && s.frame[0][0] == 100);
    assert!(rx.try_recv().is_err());
    player.stop();
    assert_eq!(next(&rx), Clear);

    let (player, doc, mut output, rx) = fixture();
    output.delay = Duration::from_secs(10);
    player.play_slots(doc, output, SlotPlan::recall(vec![5, 6, 7]))?;
    assert_eq!(next(&rx), Play(vec![5, 6, 7]));
    wait(&player, |s| s.starting_slot);
    assert!(player.interrupt(banner(180, None, 100)));
    assert_eq!(next(&rx), Tail(100));
    assert_eq!(next(&rx), Play(vec![5, 6, 7]));
    let returning = wait(&player, |s| s.starting_slot);
    assert_eq!(returning.frame[0][0], 180);
    player.seek(2, 0);
    assert_eq!(next(&rx), Play(vec![7, 5, 6]));
    wait(&player, |s| s.index == 2 && s.starting_slot);
    player.stop();
    assert_eq!(next(&rx), Clear);
    Ok(())
}

#[test]
fn blank_preempts_a_delayed_start_and_exit_cannot_restart_the_loop() -> Result<()> {
    let (mut player, doc, mut output, rx) = fixture();
    output.delay = Duration::from_secs(10);
    player.play_slots(doc, output, SlotPlan::recall(vec![5, 6, 7]))?;
    assert_eq!(next(&rx), Play(vec![5, 6, 7]));
    wait(&player, |s| s.starting_slot);
    player.blank();
    assert_eq!(next(&rx), Clear);
    let blank = wait(&player, |s| s.blanked);
    assert!(blank.slots_confirmed && !blank.starting_slot && !blank.slots_active);
    assert!(blank.pending_frame.is_none());
    player.shutdown(true);
    assert_eq!(rx.into_iter().collect::<Vec<_>>(), [Clear]);
    Ok(())
}

#[test]
fn closing_while_the_panel_starts_keeps_the_accepted_order() -> Result<()> {
    let (mut player, doc, mut output, rx) = fixture();
    output.delay = Duration::from_secs(10);
    player.play_slots(doc, output, SlotPlan::recall(vec![5, 6, 7]))?;
    assert_eq!(next(&rx), Play(vec![5, 6, 7]));
    wait(&player, |s| s.starting_slot);
    player.shutdown(true);
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn matching_the_panel_updates_only_the_local_loop_clock() -> Result<()> {
    let (player, mut doc, output, rx) = fixture();
    for cue in &mut doc.playlist_mut().items {
        cue.duration_ms = 3000;
    }
    player.play_slots(doc, output, SlotPlan::recall(vec![5, 6, 7]))?;
    assert_eq!(next(&rx), Play(vec![5, 6, 7]));
    let id = wait(&player, |s| s.slots_active).playback_id;
    assert!(!player.align_slots(id + 1, 1));
    assert!(!player.align_slots(id, 3));
    assert!(player.align_slots(id, 2));
    let matched = wait(&player, |s| s.index == 2 && s.frame[0][0] == 120);
    assert!(matched.slots_active && matched.elapsed_ms < 500);
    assert!(rx.try_recv().is_err());
    player.stop();
    assert!(!player.align_slots(id, 1));
    assert_eq!(next(&rx), Clear);
    Ok(())
}

#[test]
fn panel_finishes_a_previous_slot_before_the_requested_loop_without_an_extra_command() -> Result<()>
{
    struct Delayed(Box<Memory>);
    impl Output for Delayed {
        fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
            self.0.send(frame)
        }
    }
    impl ClipOutput for Delayed {
        fn send_clip(&mut self, frames: &[(WireFrame, u16)]) -> Result<(), String> {
            self.0.send_clip(frames)
        }
        fn play_slots(&mut self, slots: &[u8]) -> Result<(), String> {
            self.0.play_slots(slots)
        }
        fn slot_clock(&self) -> pixel_outputs::SlotClock {
            pixel_outputs::SlotClock::Finishing {
                slot: 6,
                started: Instant::now() - Duration::from_millis(100),
            }
        }
    }
    let (player, mut doc, output, rx) = fixture();
    doc.playlist_mut().items[1].duration_ms = 500;
    player.play_slots(
        doc,
        Box::new(Delayed(output)),
        SlotPlan::recall(vec![5, 6, 7]),
    )?;
    assert_eq!(next(&rx), Play(vec![5, 6, 7]));
    let initial = wait(&player, |s| {
        s.slot_pending == Some(0) && s.elapsed_ms >= 100
    });
    assert_eq!((initial.index, initial.frame[0][0]), (1, 100));
    assert_eq!(initial.pending_frame.unwrap().pixels[0][0], 80);
    assert!(player.align_slots(initial.playback_id, 1));
    wait(&player, |s| s.slot_pending == Some(0) && s.elapsed_ms < 100);
    let active = wait(&player, |s| {
        s.slots_active && s.index == 0 && s.slot_pending.is_none()
    });
    assert!(active.pending_frame.is_none());
    assert!(rx.try_recv().is_err());
    player.seek(2, 0);
    assert_eq!(next(&rx), Play(vec![7, 5, 6]));
    wait(&player, |s| s.slot_pending == Some(2));
    assert!(player.interrupt(banner(180, None, 100)));
    assert_eq!(next(&rx), Tail(100));
    assert_eq!(next(&rx), Play(vec![7, 5, 6]));
    player.stop();
    assert_eq!(next(&rx), Clear);

    let (player, mut doc, output, rx) = fixture();
    doc.playlist_mut().items[1].duration_ms = 80;
    player.play_slots(
        doc,
        Box::new(Delayed(output)),
        SlotPlan::recall(vec![5, 6, 7]),
    )?;
    assert_eq!(next(&rx), Play(vec![5, 6, 7]));
    let start = wait(&player, |s| s.slots_active);
    assert_eq!((start.index, start.slot_pending), (0, None));
    player.stop();
    assert_eq!(next(&rx), Clear);
    Ok(())
}

#[test]
fn quitting_preserves_confirmed_loops_only_when_requested() -> Result<()> {
    for (keep, pause, stop) in [
        (true, false, false),
        (true, true, false),
        (false, false, false),
        (true, false, true),
    ] {
        let (mut player, mut doc, output, rx) = fixture();
        for cue in &mut doc.playlist_mut().items {
            cue.duration_ms = 8000;
        }
        let order = vec![5, 6, 7];
        player.play_slots(doc, output, SlotPlan::recall(order.clone()))?;
        assert_eq!(next(&rx), Play(order.clone()));
        wait(&player, |s| s.slots_active);
        if pause {
            player.pause();
            assert_eq!(next(&rx), Tail(10));
            wait(&player, |s| s.paused && !s.slots_active);
        }
        if stop {
            player.stop();
        }
        player.shutdown(keep);
        if stop || !keep {
            assert_eq!(next(&rx), Clear);
        } else if pause {
            assert_eq!(next(&rx), Play(order));
        }
        assert!(rx.try_recv().is_err());
    }
    Ok(())
}

#[test]
fn blank_during_install_waits_for_the_current_write_and_never_repeats_it() -> Result<()> {
    let (player, doc, mut output, rx) = fixture();
    let (release, ack) = mpsc::channel();
    output.store_ack = Some(ack);
    player.play_slots(doc, output, SlotPlan::install(vec![1, 2, 3]))?;
    assert_eq!(next(&rx), Store(1));
    player.blank();
    release.send(())?;
    assert_eq!(next(&rx), Clear);
    wait(&player, |s| s.blanked);
    assert!(rx.try_recv().is_err());
    player.resume();
    for event in [Store(2), Store(3), Play(vec![1, 2, 3])] {
        assert_eq!(next(&rx), event);
    }
    let resumed = wait(&player, |s| s.slots_active);
    assert!(!resumed.blanked);
    assert_eq!(resumed.slot_writes, 3);
    player.stop();
    assert_eq!(next(&rx), Clear);
    Ok(())
}

#[test]
fn one_upload_per_cue_then_no_traffic_across_boundaries_and_wrap() -> Result<()> {
    let (player, doc, output, rx) = fixture();
    player.play_slots(doc, output, SlotPlan::install(vec![1, 2, 3]))?;
    for event in [Store(1), Store(2), Store(3), Play(vec![1, 2, 3])] {
        assert_eq!(next(&rx), event);
    }
    wait(&player, |s| s.slots_active && s.index == 2);
    let s = wait(&player, |s| s.slots_active && s.index == 0);
    assert_eq!(s.sent, 3);
    assert_eq!(s.frame[0][0], 80);
    player.stop();
    assert_eq!(next(&rx), Clear);
    Ok(())
}

#[test]
fn recall_and_next_only_select_slots_and_partial_seek_rejoins_loop() -> Result<()> {
    let (player, mut doc, output, rx) = fixture();
    for cue in &mut doc.playlist_mut().items {
        cue.duration_ms = 8000;
    }
    player.play_slots(doc, output, SlotPlan::recall(vec![5, 6, 7]))?;
    assert_eq!(next(&rx), Play(vec![5, 6, 7]));
    player.next();
    assert_eq!(next(&rx), Play(vec![6, 7, 5]));
    player.seek(2, 7800);
    assert_eq!(next(&rx), Tail(200));
    assert_eq!(next(&rx), Play(vec![5, 6, 7]));
    player.pause();
    assert_eq!(next(&rx), Tail(10));
    wait(&player, |s| s.paused && !s.slots_active);
    player.seek(1, 0);
    assert_eq!(next(&rx), Play(vec![6, 7, 5]));
    player.stop();
    assert_eq!(next(&rx), Clear);
    Ok(())
}

#[test]
fn invalid_last_clip_prevents_all_writes_and_failed_write_never_starts_slots() -> Result<()> {
    for invalid in [true, false] {
        let (player, doc, mut output, rx) = fixture();
        output.invalid = invalid.then_some(3);
        output.failed = Some(2);
        player.play_slots(doc, output, SlotPlan::install(vec![1, 2, 3]))?;
        let s = wait(&player, |s| !s.playing);
        assert!(!s.slots_confirmed);
        assert_eq!(s.output_failed, !invalid);
        if invalid {
            assert!(s.error.unwrap().contains("oversized"));
        } else {
            assert!(s.error.unwrap().contains("write failed"));
            assert_eq!(next(&rx), Store(1));
            assert_eq!(next(&rx), Store(2));
            assert_eq!(next(&rx), Clear);
        }
        assert!(rx.try_recv().is_err());
    }
    Ok(())
}

#[test]
fn sync_uploads_only_the_changed_slot_then_reuses_the_repeated_cue() -> Result<()> {
    let (player, mut doc, output, rx) = fixture();
    let repeated = doc.playlist().items[0].clone();
    doc.playlist_mut().items[2] = repeated;
    let frames = crate::sample(&doc.prepare(&registry(), "scene-2")?, &doc.wall()?, 180)?;
    player.play_slots(
        doc,
        output,
        SlotPlan::sync(vec![6, 8, 6], vec![(1, frames)]),
    )?;
    assert_eq!(next(&rx), Store(8));
    assert_eq!(next(&rx), Play(vec![6, 8, 6]));
    let live = wait(&player, |s| s.slots_active);
    assert_eq!(live.slot_writes, 1);
    assert_eq!(live.slot_order, [6, 8, 6]);
    player.stop();
    assert_eq!(next(&rx), Clear);
    Ok(())
}

#[test]
fn invalid_slot_plans_are_rejected_before_connection_use() {
    let (_, mut doc, _, _) = fixture();
    for order in [vec![0, 1, 2], vec![1, 2, 101], vec![1, 1, 2], vec![1, 2]] {
        assert!(SlotPlan::install(order).check(&doc).is_err());
    }
    let plan = SlotPlan::install(vec![1, 2, 3]);
    doc.playlist_mut().looped = false;
    assert!(plan.check(&doc).is_err());
    doc.playlist_mut().looped = true;
    doc.playlist_mut().items[1].duration_ms = 101;
    assert!(plan.check(&doc).is_err());
    doc.playlist_mut().items[1].duration_ms = 10_001;
    assert!(plan.check(&doc).is_err());
}

#[test]
fn event_slots_must_be_spare_and_validated_before_any_persistent_write() -> Result<()> {
    let (player, doc, mut output, rx) = fixture();
    for slots in [
        vec![(0, None)],
        vec![(11, None)],
        vec![(3, None)],
        vec![(4, None), (4, None)],
        vec![(4, Some(vec![]))],
    ] {
        assert!(
            SlotPlan::recall(vec![1, 2, 3])
                .with_events(slots)
                .check(&doc)
                .is_err()
        );
    }
    let frames = crate::sample(&doc.prepare(&registry(), "scene-1")?, &doc.wall()?, 180)?;
    output.invalid = Some(8);
    let plan = SlotPlan::install(vec![1, 2, 3]).with_events(vec![(8, Some(frames))]);
    player.play_slots(doc, output, plan)?;
    let stopped = wait(&player, |s| !s.playing);
    assert!(stopped.error.unwrap().contains("oversized"));
    assert!(!stopped.slots_confirmed);
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn event_recall_then_temporary_score_resumes_remaining_tail_and_rotates_the_loop() -> Result<()> {
    let (player, mut doc, output, rx) = fixture();
    for item in &mut doc.playlist_mut().items {
        item.duration_ms = 700;
    }
    let intro = banner(200, Some(8), 180);
    let scene = intro.scene.prepare(&registry(), doc.wall()?.size())?;
    let frames = crate::sample(&scene, &doc.wall()?, intro.duration_ms)?;
    let plan = SlotPlan::recall(vec![1, 2, 3]).with_events(vec![(8, Some(frames)), (9, None)]);
    player.play_slots(doc, output, plan)?;
    assert_eq!(next(&rx), Store(8));
    assert_eq!(next(&rx), Play(vec![1, 2, 3]));
    let live = wait(&player, |s| s.slots_active && s.elapsed_ms >= 50);
    assert_eq!(live.slot_order, [1, 2, 3]);
    assert_eq!(live.event_slots, [8, 9]);
    assert_eq!((live.slot_count, live.slot_writes, live.sent), (5, 1, 1));
    assert!(player.interrupt_many(vec![intro, banner(220, Some(2), 160)]));
    assert_eq!(next(&rx), Play(vec![8]));
    let frozen = wait(&player, |s| {
        s.event.as_deref() == Some("Event 200") && !s.uploading
    });
    assert_eq!(frozen.frame[0][0], 200);
    assert!(!frozen.slots_active);
    assert_eq!(next(&rx), Tail(160));
    let score = wait(&player, |s| {
        s.event.as_deref() == Some("Event 220") && !s.uploading
    });
    assert_eq!(score.elapsed_ms, frozen.elapsed_ms);
    assert_eq!(next(&rx), Tail((700 - frozen.elapsed_ms).div_ceil(10) * 10));
    assert_eq!(next(&rx), Play(vec![2, 3, 1]));
    let resumed = wait(&player, |s| s.slots_active && s.index == 1);
    assert!(resumed.event.is_none());
    assert_eq!(
        (resumed.slot_count, resumed.slot_writes, resumed.sent),
        (5, 1, 3)
    );
    player.stop();
    assert_eq!(next(&rx), Clear);
    Ok(())
}

#[test]
fn explicit_native_controls_preempt_an_event_without_replaying_a_stale_tail() -> Result<()> {
    let (player, mut doc, output, rx) = fixture();
    for item in &mut doc.playlist_mut().items {
        item.duration_ms = 8000;
    }
    let plan = SlotPlan::recall(vec![1, 2, 3]).with_events(vec![(8, None)]);
    player.play_slots(doc, output, plan)?;
    assert_eq!(next(&rx), Play(vec![1, 2, 3]));
    for control in 0..3 {
        assert!(player.interrupt_many(vec![banner(200, Some(8), 9000), banner(220, None, 1000)]));
        assert_eq!(next(&rx), Play(vec![8]));
        let alert = wait(&player, |s| s.event.is_some() && !s.uploading);
        assert_eq!(alert.recalled_slot, Some(8));
        match control {
            0 => {
                player.next();
                assert_eq!(next(&rx), Play(vec![2, 3, 1]));
            }
            1 => {
                player.seek(2, 2000);
                assert_eq!(next(&rx), Tail(6000));
            }
            _ => {
                player.stop();
                assert_eq!(next(&rx), Clear);
            }
        }
    }
    assert!(wait(&player, |s| !s.playing).event.is_none());
    assert!(rx.try_recv().is_err());
    Ok(())
}
