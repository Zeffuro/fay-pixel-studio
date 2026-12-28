use super::*;
use crate::playback::{ScheduleRun, SequenceEnd};
use std::time::SystemTime;

struct Bank {
    log: Recorder,
    ack: mpsc::Receiver<()>,
    cached: Vec<(u8, u8)>,
}

impl Output for Bank {
    fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
        self.log.send(frame)
    }
}

impl ClipOutput for Bank {
    fn managed_slots(&self) -> u8 {
        4
    }

    fn preload_plan(&self, clips: &[Vec<(WireFrame, u16)>], reserved: &[u8]) -> Vec<(usize, u8)> {
        assert_eq!(reserved, [1, 4]);
        assert_eq!(clips.len(), 2);
        vec![(0, 3), (1, 2)]
    }

    fn validate_slot(&self, slot: u8, _: &[(WireFrame, u16)]) -> Result<(), String> {
        assert!(matches!(slot, 2 | 3));
        Ok(())
    }

    fn store_clip(&mut self, slot: u8, frames: &[(WireFrame, u16)]) -> Result<(), String> {
        let color = frames[0].0.pixels[0][0];
        self.log.events.send((slot, color.into())).unwrap();
        if slot == 3 {
            self.ack
                .recv_timeout(Duration::from_secs(3))
                .map_err(|_| "missing ACK")?;
        }
        self.cached.push((color, slot));
        Ok(())
    }

    fn play_slots(&mut self, slots: &[u8]) -> Result<(), String> {
        self.log.play_slots(slots)
    }

    fn send_clip(&mut self, frames: &[(WireFrame, u16)]) -> Result<(), String> {
        self.log.send_clip(frames)
    }

    fn play_timed_clip(&mut self, frames: &[(WireFrame, u16)]) -> Result<Option<u8>, String> {
        let color = frames[0].0.pixels[0][0];
        if let Some(&(_, slot)) = self.cached.iter().find(|(c, _)| *c == color) {
            self.play_slots(&[slot])?;
            Ok(Some(slot))
        } else {
            self.send_clip(frames)?;
            Ok(None)
        }
    }
}

type BankEvents = mpsc::Receiver<(u8, u64)>;

fn start_bank(player: &Playback) -> Result<(mpsc::Sender<()>, BankEvents)> {
    let (release, ack) = mpsc::channel();
    let (log, rx) = recorder(None);
    let output = Bank {
        log,
        ack,
        cached: vec![],
    };
    let mut doc = project(&[80], 5000);
    doc.playlist_mut().looped = true;
    let plan = SlotPlan::recall(vec![1]).with_events(vec![(4, None)]);
    player.play_slots(doc, Box::new(output), plan)?;
    assert_eq!(next(&rx), (1, 0));
    Ok((release, rx))
}

fn cues(intro: u64) -> Vec<Interrupt> {
    [
        (80, 0, intro),
        (120, 6000, 18000),
        (120, 6000, 18000),
        (140, 6000, 6000),
    ]
    .map(|(color, period, duration_ms)| Interrupt {
        scene: scene(color, period),
        duration_ms,
        slot: None,
    })
    .into()
}

#[test]
fn rehearsal_waits_for_storage_then_recalls_the_loop() -> Result<()> {
    let player = player()?;
    let (release, rx) = start_bank(&player)?;
    let (run, clock) = ScheduleRun::rehearsal(cues(200));
    assert!(player.schedule_run(player.status().playback_id, run, SequenceEnd::Direct));
    assert_eq!(next(&rx), (3, 60));
    thread::sleep(Duration::from_millis(300));
    assert_eq!(clock.elapsed(), None);
    release.send(())?;
    assert_eq!(next(&rx), (2, 70));
    assert_eq!(next(&rx), (40, 0));
    assert!(clock.elapsed().is_some());
    assert_eq!(next(&rx), (3, 0));
    wait(&player, |s| s.scheduled && s.recalled_slot == Some(3));
    player.stop();
    Ok(())
}

#[test]
fn cancelling_an_upload_does_not_store_the_next_loop_or_start_the_countdown() -> Result<()> {
    let player = player()?;
    let (release, rx) = start_bank(&player)?;
    let run = ScheduleRun::calendar(cues(300_000), SystemTime::now(), true);
    let handle = run.preload_loops().unwrap();
    assert!(player.schedule_run(player.status().playback_id, run, SequenceEnd::Direct));
    assert_eq!(next(&rx), (3, 60));
    player.cancel_schedule();
    release.send(())?;
    let back = next(&rx);
    assert!(back == (1, 0) || back.0 == 40);
    assert!(!handle.preload_failed());
    wait(&player, |s| {
        !s.scheduled && s.event.is_none() && !s.uploading
    });
    player.stop();
    Ok(())
}

#[test]
fn late_calendar_join_does_not_delay_a_running_countdown_for_storage() -> Result<()> {
    let player = player()?;
    let (_release, rx) = start_bank(&player)?;
    let start = SystemTime::now() - Duration::from_secs(250);
    let run = ScheduleRun::calendar(cues(300_000), start, true);
    let _handle = run.preload_loops().unwrap();
    assert!(player.schedule_run(player.status().playback_id, run, SequenceEnd::Direct));
    assert_eq!(next(&rx), (40, 0));
    wait(&player, |s| s.scheduled && s.event_elapsed_ms >= 250_000);
    player.stop();
    Ok(())
}

#[test]
fn failed_store_reports_the_exact_batch_for_recovery() -> Result<()> {
    let player = player()?;
    let (release, rx) = start_bank(&player)?;
    let run = ScheduleRun::calendar(cues(300_000), SystemTime::now(), true);
    let handle = run.preload_loops().unwrap();
    assert!(player.schedule_run(player.status().playback_id, run, SequenceEnd::Direct));
    assert_eq!(next(&rx), (3, 60));
    drop(release);
    wait(&player, |s| !s.playing && s.output_failed);
    assert!(handle.preload_failed());
    Ok(())
}
