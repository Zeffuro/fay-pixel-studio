use super::{Celebration, Editor, Local, MIDNIGHT, Result, celebration};
use anyhow::ensure;
use chrono::Datelike;
use pixel_core::Scene;
use pixel_show::playback::{Interrupt, ScheduleRun, SequenceEnd};

pub(super) fn set_clock(scene: &mut Scene, epoch: i64, before: i64) {
    for layer in &mut scene.layers {
        if layer.kind == "countdown" {
            layer.settings["_preview_now_ms"] = (epoch - before).into();
        }
    }
}

fn sequence(config: &Celebration, size: (u32, u32)) -> Result<Vec<Interrupt>> {
    let doc = config.build(size, Local::now().year() + 1);
    let epoch = celebration::preview_epoch();
    let mut cues = Vec::new();
    let mut start = 0;
    for item in doc.sequence()?.items() {
        let end = start + item.duration_ms;
        if end > MIDNIGHT - 15_000 && !(MIDNIGHT + 15_000..MIDNIGHT + 60_000).contains(&start) {
            let from = start.max(MIDNIGHT - 15_000);
            let mut scene = doc.scenes[&item.scene_id].clone();
            set_clock(&mut scene, epoch, MIDNIGHT as i64 - from as i64);
            cues.push(Interrupt {
                scene,
                duration_ms: (end - from).min(15_000),
                slot: None,
            });
            if start >= MIDNIGHT + 60_000 {
                break;
            }
        }
        start = end;
    }
    Ok(cues)
}

pub(super) fn ready(editor: &Editor) -> bool {
    let status = &editor.snapshot;
    editor.devices.live
        && status.playing
        && !editor.busy()
        && !status.blanked
        && !status.paused
        && !status.scheduled
        && status.schedule_pending == 0
        && (status.live_scene || status.event.is_none())
}

pub(super) fn start(
    editor: &Editor,
    config: &Celebration,
    size: (u32, u32),
) -> Result<std::sync::Arc<pixel_show::playback::CalendarStatus>> {
    let cues = sequence(config, size)?;
    let (run, clock) = ScheduleRun::rehearsal(cues);
    ensure!(
        editor
            .player
            .schedule_run(editor.snapshot.playback_id, run, SequenceEnd::Direct),
        "{}",
        editor.lang.t("schedule-busy")
    );
    Ok(clock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rehearsal_finishes_on_one_panel_loop_without_waiting_for_new_year() -> Result<()> {
        let cues = sequence(&Celebration::default(), (64, 16))?;
        assert_eq!(
            cues.iter().map(|c| c.duration_ms).collect::<Vec<_>>(),
            [5000, 10000, 15000, 6000]
        );
        let clock = |i: usize| {
            cues[i].scene.layers.last().unwrap().settings["_preview_now_ms"]
                .as_i64()
                .unwrap()
        };
        assert_eq!(clock(2) - clock(0), 15_000);
        assert_eq!(clock(2) - clock(1), 10_000);
        assert_eq!(cues[3].scene.layers[0].kind, "pixel-art");
        assert!(cues.iter().all(|c| c.slot.is_none()));
        Ok(())
    }
}
