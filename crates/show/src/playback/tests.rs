mod blank;
mod events;
mod native;
mod schedule;
mod sequence_end;
mod storage;
use super::*;
use pixel_core::{Descriptor, Layer, Scene, Source};
use pixel_outputs::{Panel, VirtualOutput, WireFrame};
use serde_json::json;
use std::sync::mpsc;

struct Color(u8);

impl Source for Color {
    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        pixels.fill([self.0, ms as u8, 0, 255]);
    }
}

fn registry() -> Registry {
    let mut registry = Registry::default();
    registry
        .add(Descriptor {
            id: "color",
            title: "Color",
            defaults: json!(0),
            fields: vec![],
            prepare: |settings, _| Ok(Box::new(Color(settings.as_u64().unwrap() as u8))),
        })
        .unwrap();
    registry
}

fn project(colors: &[u8], duration: u64) -> Project {
    let mut project = Project::default();
    project.panels[0] = Panel::new("one", 0, 2, 1);
    for color in colors {
        project.add_scene(
            Scene {
                name: format!("Color {color}"),
                layers: vec![Layer::new("color", json!(color))],
            },
            duration,
        );
    }
    project
}

fn wait(playback: &Playback, ready: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let start = Instant::now();
    loop {
        let status = playback.status();
        if ready(&status) {
            return status;
        }
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "Playback timeout: {status:?}"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn seeking_through_a_transition_matches_rendered_output_and_preview() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let output = VirtualOutput::default();
    let mut doc = project(&[80, 120], 10_000);
    doc.playlist_mut().transition.style = pixel_core::TransitionStyle::Fade;
    player.play(doc.clone(), vec![Box::new(output.clone())])?;
    wait(&player, |s| s.sent > 0);
    player.pause();
    wait(&player, |s| s.paused);
    player.seek(1, 250);
    let at = wait(&player, |s| s.index == 1 && !s.paused);
    let red = 80 + (40 * at.elapsed_ms.min(500) + 250) / 500;
    assert_eq!(at.frame[0][0], red as u8);
    wait(&player, |_| {
        output
            .latest()
            .is_some_and(|wire| (50..=60).contains(&wire.pixels[0][0]))
    });
    player.preview_at(doc, 1, 250)?;
    let preview = wait(&player, |s| s.index == 1 && s.elapsed_ms >= 250);
    let red = 80 + (40 * preview.elapsed_ms.min(500) + 250) / 500;
    assert_eq!(preview.frame[0][0], red as u8);
    Ok(())
}

#[test]
fn pause_next_resume_and_stop_drive_live_and_preview_pixels() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let output = VirtualOutput::default();
    player.play(project(&[80, 120], 10_000), vec![Box::new(output.clone())])?;
    let initial = wait(&player, |s| s.elapsed_ms > 0 && s.sent > 0);
    assert_eq!(initial.scene, "Color 80");
    assert_eq!(initial.routes.len(), 1);
    assert_eq!(initial.routes[0].sent, initial.sent);
    assert!(initial.routes[0].last_write.is_some());
    assert_eq!(initial.size, (2, 1));
    assert_eq!(initial.frame[0], [80, initial.elapsed_ms as u8, 0]);
    assert_eq!(output.latest().unwrap().pixels[0][0], 40);
    player.pause();
    let frozen = wait(&player, |s| s.paused);
    thread::sleep(Duration::from_millis(75));
    assert_eq!(player.status().elapsed_ms, frozen.elapsed_ms);
    player.next();
    let next = wait(&player, |s| s.index == 1 && s.paused);
    assert!(next.playing);
    assert_eq!(next.duration_ms, 10_000);
    assert_eq!(next.elapsed_ms, 0);
    assert_eq!(next.frame[0], [120, 0, 0]);
    player.resume();
    wait(&player, |s| !s.paused && s.elapsed_ms > 0);
    assert_eq!(output.latest().unwrap().pixels[0][0], 60);
    player.stop();
    let stopped = wait(&player, |s| !s.playing);
    assert!(stopped.error.is_none());
    assert_eq!(stopped.frame.as_slice(), [[0; 3]; 2]);
    assert_eq!(output.latest().unwrap().pixels, [[0; 3]; 2]);
    Ok(())
}

#[test]
fn automatic_end_clears_and_invalid_play_does_not_replace_active_job() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let output = VirtualOutput::default();
    player.play(project(&[30, 50], 150), vec![Box::new(output.clone())])?;
    assert!(player.play(Project::default(), vec![]).is_err());
    let mut invalid = project(&[10], 100);
    invalid.panels.push(Panel::new("two", 1, 2, 1));
    assert!(
        player
            .play(invalid, vec![Box::new(output.clone())])
            .is_err()
    );
    let stopped = wait(&player, |s| !s.playing);
    assert_eq!(stopped.index, 1);
    assert_eq!(stopped.scene, "Color 50");
    assert_eq!(output.latest().unwrap().pixels, [[0; 3]; 2]);
    Ok(())
}

#[test]
fn source_failure_clears_panels_and_worker_can_restart() -> Result<()> {
    let player = Playback::new(Arc::new(registry()));
    let output = VirtualOutput::default();
    let mut bad = project(&[1], 1000);
    bad.scenes.values_mut().next().unwrap().layers[0].kind = "missing".into();
    player.play(bad, vec![Box::new(output.clone())])?;
    let failed = wait(&player, |s| !s.playing);
    assert!(failed.error.unwrap().contains("missing"));
    assert_eq!(output.latest().unwrap().pixels, [[0; 3]; 2]);
    player.play(project(&[2], 10_000), vec![])?;
    let preview = wait(&player, |s| s.frame[0][0] == 2);
    assert!(preview.error.is_none());
    assert_eq!(preview.sent, 0);
    Ok(())
}

#[test]
fn failed_panel_is_visible_while_another_route_plays_and_drop_clears_it() -> Result<()> {
    struct Offline;
    impl Output for Offline {
        fn send(&mut self, _: &WireFrame) -> Result<(), String> {
            Err("offline".into())
        }
    }
    let player = Playback::new(Arc::new(registry()));
    let output = VirtualOutput::default();
    let mut show = project(&[40], 10_000);
    show.panels.push(Panel::new("two", 1, 1, 2));
    player.play(show, vec![Box::new(Offline), Box::new(output.clone())])?;
    let live = wait(&player, |s| s.error.is_some() && s.sent > 0);
    assert_eq!(live.error.as_deref(), Some("offline"));
    assert!(live.playing);
    let wire = output.latest().unwrap();
    assert_eq!(wire.panel_id, "two");
    assert_eq!(wire.pixels[0][0], 20);
    drop(player);
    assert_eq!(output.latest().unwrap().pixels, [[0; 3]; 2]);
    Ok(())
}

#[test]
fn switching_while_preparing_never_publishes_the_old_scene() -> Result<()> {
    type Gate = (mpsc::Sender<()>, mpsc::Receiver<()>);
    static GATE: Mutex<Option<Gate>> = Mutex::new(None);
    struct Log(mpsc::Sender<u8>);
    impl Output for Log {
        fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
            self.0.send(frame.pixels[0][0]).unwrap();
            Ok(())
        }
    }
    let (entered, started) = mpsc::channel();
    let (release, blocked) = mpsc::channel();
    *GATE.lock().unwrap() = Some((entered, blocked));
    let mut registry = registry();
    registry.add(Descriptor {
        id: "blocked",
        title: "Blocked",
        defaults: json!(null),
        fields: vec![],
        prepare: |_, _| {
            let (entered, blocked) = GATE.lock().unwrap().take().unwrap();
            entered.send(())?;
            blocked.recv_timeout(Duration::from_secs(3))?;
            Ok(Box::new(Color(250)))
        },
    })?;
    let player = Playback::new(Arc::new(registry));
    let mut old = project(&[250], 10_000);
    old.scenes.values_mut().next().unwrap().layers[0].kind = "blocked".into();
    let (log, seen) = mpsc::channel();
    player.play(old, vec![Box::new(Log(log))])?;
    started.recv_timeout(Duration::from_secs(3))?;
    player.play(project(&[35], 10_000), vec![])?;
    release.send(())?;
    let now = wait(&player, |s| s.scene == "Color 35");
    assert_eq!(now.frame[0][0], 35);
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), [0]);
    Ok(())
}
