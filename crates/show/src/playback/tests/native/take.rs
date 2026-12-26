use super::super::events::banner;
use super::*;
use pixel_core::{Transition, TransitionStyle};

fn fade(duration_ms: u64) -> Transition {
    Transition {
        style: TransitionStyle::Fade,
        duration_ms,
    }
}

fn clock() -> Scene {
    Scene {
        name: "Clock".into(),
        layers: vec![Layer::new("test-clock", json!({}))],
    }
}

#[test]
fn manual_take_blends_program_and_wire_then_restores_native_program_and_slot() -> Result<()> {
    let player = Playback::new(Arc::new(with_text()));
    let (output, rx) = recorder(None);
    let mut doc = project(&[240], 8000);
    doc.playlist_mut().looped = true;
    player.play_slots(doc, Box::new(output), SlotPlan::recall(vec![4]))?;
    assert_eq!(next(&rx), (4, 0));
    let active = wait(&player, |s| s.slots_active && s.frame[0][0] == 240);
    let held = player
        .show_live_with_transition(active.playback_id, clock(), Resume::RecallSlot, fade(400))
        .unwrap();
    let mid = wait(&player, |s| {
        s.live_scene && (90..240).contains(&s.frame[0][0])
    });
    assert!(mid.live_frames && !mid.native_program && !mid.slots_active);
    let mut intermediate = false;
    loop {
        let frame = next(&rx);
        if frame == (3, u64::MAX - 1) {
            break;
        }
        assert_eq!(frame.1, 0);
        intermediate |= (45..120).contains(&frame.0);
    }
    assert!(intermediate);
    let done = wait(&player, |s| s.native_program && !s.uploading);
    assert_eq!(done.frame[0], [88, 0, 0]);
    assert!(!done.live_frames);
    drop(held);
    assert_eq!(next(&rx), (4, 0));
    assert_eq!(wait(&player, |s| s.slots_active).slot_writes, 0);
    player.stop();
    assert_eq!(next(&rx), (0, 0));
    Ok(())
}

#[test]
fn alert_preempts_manual_take_and_resumes_target_without_replaying_the_blend() -> Result<()> {
    let player = Playback::new(Arc::new(with_text()));
    let (output, rx) = recorder(None);
    let mut held = player.play_scene_clips(project(&[], 0), clock(), Box::new(output))?;
    assert_eq!(next(&rx), (3, u64::MAX - 1));
    let text = Scene {
        name: "New".into(),
        layers: vec![Layer::new("letters", json!({}))],
    };
    held.update_with_transition(text, fade(5000));
    wait(&player, |s| s.live_frames && s.frame[0][0] > 88);
    assert!(player.interrupt(banner(180, None, 150)));
    loop {
        let frame = next(&rx);
        if frame == (90, 150) {
            break;
        }
        assert_eq!(frame.1, 0);
    }
    wait(&player, |s| s.event.as_deref() == Some("Event 180"));
    let resumed = next(&rx);
    assert_eq!(resumed.1, u64::MAX);
    let done = wait(&player, |s| s.native_text && !s.uploading);
    assert_eq!(done.frame[0], [200, 0, 0]);
    assert!(held.active());
    player.stop();
    assert_eq!(next(&rx), (0, 0));
    Ok(())
}

#[test]
fn replacing_a_manual_take_blends_from_visible_pixels_then_cut_and_blank_win() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let output = VirtualOutput::default();
    let mut held = player.play_scene(
        project(&[], 0),
        banner(40, None, 100).scene,
        vec![Box::new(output.clone())],
    )?;
    wait(&player, |s| s.live_scene && s.sent > 0);
    held.update_with_transition(banner(240, None, 100).scene, fade(1500));
    wait(&player, |s| (60..180).contains(&s.frame[0][0]));
    wait(&player, |_| {
        output
            .latest()
            .is_some_and(|f| (30..90).contains(&f.pixels[0][0]))
    });
    held.update_with_transition(banner(20, None, 100).scene, fade(5000));
    let replacement = wait(&player, |s| s.event.as_deref() == Some("Event 20"));
    assert!((50..230).contains(&replacement.frame[0][0]));
    held.update(banner(180, None, 100).scene);
    let cut = wait(&player, |s| s.event.as_deref() == Some("Event 180"));
    assert_eq!(cut.frame[0][0], 180);
    held.update_with_transition(banner(60, None, 100).scene, fade(5000));
    wait(&player, |s| (61..180).contains(&s.frame[0][0]));
    player.blank();
    assert_eq!(wait(&player, |s| s.blanked).frame[0], [0; 3]);
    player.resume();
    let resumed = wait(&player, |s| s.live_scene && !s.blanked);
    assert_eq!(resumed.frame[0][0], 60);
    player.stop();
    Ok(())
}
