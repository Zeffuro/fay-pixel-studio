use super::*;
use pixel_core::{Layer, Registry};
use pixel_outputs::{ClipOutput, Output, WireFrame};
use pixel_show::Project;
use std::{
    sync::{Arc, mpsc},
    time::Duration,
};

struct Panel {
    frames: mpsc::Sender<bool>,
    resume: mpsc::Receiver<()>,
}

#[test]
fn studio_take_wipes_a_still_preview_without_changing_playlist_transitions() -> anyhow::Result<()> {
    let mut defaults: crate::settings::EditorDefaults = serde_json::from_str("{}")?;
    assert!(!defaults.studio_transition.active());
    defaults.studio_transition.style = pixel_core::TransitionStyle::Wipe;
    defaults.studio_transition.duration_ms = u64::MAX;
    defaults.normalize();
    assert_eq!(defaults.studio_transition.duration_ms, 10_000);
    defaults.studio_transition.duration_ms = 500;
    let saved = serde_json::to_string(&defaults)?;
    let restored: crate::settings::EditorDefaults = serde_json::from_str(&saved)?;
    assert_eq!(restored.studio_transition, defaults.studio_transition);

    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    let player = Playback::new(Arc::new(registry));
    let mut doc = Project::default();
    let still = |name: &str, red: u8| Scene {
        name: name.into(),
        layers: vec![Layer::new(
            "solid",
            serde_json::json!({"color": [red, 0, 0]}),
        )],
    };
    doc.add_scene(still("A", 40), 10_000);
    let scene = still("B", 200);
    let id = doc.insert_scene(scene.clone());
    let mut held = Held::default();
    player.play(doc.clone(), vec![])?;
    let wait = |ready: fn(&pixel_show::playback::Snapshot) -> bool| {
        let start = std::time::Instant::now();
        loop {
            let current = player.status();
            if ready(&current) {
                return current;
            }
            assert!(start.elapsed() < Duration::from_secs(3), "{current:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let original = wait(|s| s.frame[0][0] == 40);
    assert!(held.show_with_transition(
        &player,
        original.playback_id,
        Request {
            id: Some(id),
            scene
        },
        restored.studio_transition,
    ));
    wait(|s| s.live_scene && s.frame[0][0] == 200 && s.frame.last().unwrap()[0] == 40);
    wait(|s| s.live_scene && s.frame.iter().all(|pixel| pixel[0] == 200));
    assert!(!doc.playlist().transition.active());
    held.stop();
    wait(|s| !s.live_scene && s.frame[0][0] == 40);
    Ok(())
}

impl Output for Panel {
    fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
        self.frames
            .send(frame.pixels.iter().any(|rgb| *rgb != [0; 3]))
            .unwrap();
        self.resume
            .recv_timeout(Duration::from_secs(3))
            .map_err(|e| e.to_string())
    }
}

impl ClipOutput for Panel {
    fn send_clip(&mut self, frames: &[(WireFrame, u16)]) -> Result<(), String> {
        self.send(&frames[0].0)
    }
}

#[test]
fn visibility_follows_latest_edit_during_a_blocked_panel_write() -> anyhow::Result<()> {
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    let registry = Arc::new(registry);
    let mut doc = Project::default();
    let scene = Scene {
        name: "Live".into(),
        layers: vec![Layer::new("clock", serde_json::json!({}))],
    };
    let id = doc.insert_scene(scene.clone());
    let mut player = Playback::new(registry.clone());
    let (frames, rx) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    let handle = player.play_scene_clips(
        doc.clone(),
        scene.clone(),
        Box::new(Panel { frames, resume }),
    )?;
    let mut held = Held::default();
    held.attach(
        handle,
        Request {
            scene,
            id: Some(id.clone()),
        },
    );
    let next = || rx.recv_timeout(Duration::from_secs(3));
    assert!(next()?);
    assert!(player.status().uploading);
    let first = player.status().pending_frame.unwrap().pixels;
    assert!(first.iter().any(|pixel| *pixel != [0; 3]));
    doc.scenes.get_mut(&id).unwrap().layers[0].visible = false;
    held.sync_edits(&doc, &registry, false);
    assert!(held.current().unwrap().request.scene.layers[0].visible);
    held.0.as_mut().unwrap().auto = true;
    held.sync_canvas(true, &doc, &registry, false);
    assert!(held.request().unwrap().scene.layers[0].visible);
    for visible in [false, true, false] {
        doc.scenes.get_mut(&id).unwrap().layers[0].visible = visible;
        held.sync_canvas(false, &doc, &registry, false);
        assert_eq!(
            held.current().unwrap().request.scene.layers[0].visible,
            visible
        );
    }
    release.send(())?;
    assert!(!next()?);
    let pending = player.status();
    assert_eq!(pending.frame, first);
    assert!(
        pending
            .pending_frame
            .unwrap()
            .pixels
            .iter()
            .all(|pixel| *pixel == [0; 3])
    );
    doc.scenes.get_mut(&id).unwrap().layers[0].visible = true;
    held.sync_edits(&doc, &registry, false);
    release.send(())?;
    assert!(next()?);
    held.detach_missing(&doc);
    assert_eq!(held.scene_id(), Some(id.as_str()));
    let replaced = doc.scenes.remove(&id).unwrap();
    held.detach_missing(&doc);
    assert_eq!(doc.insert_scene(replaced), id);
    assert!(held.active() && !held.direct_eq() && held.scene_id().is_none());
    doc.scenes.get_mut(&id).unwrap().layers[0].visible = false;
    held.sync_edits(&doc, &registry, false);
    assert!(held.current().unwrap().request.scene.layers[0].visible);
    let second = doc.insert_scene(doc.scenes[&id].clone());
    assert!(held.show(
        &player,
        player.status().playback_id,
        Request {
            scene: doc.scenes[&second].clone(),
            id: Some(second)
        }
    ));
    assert!(held.current().unwrap().auto);
    held.stop();
    release.send(())?;
    assert!(!next()?);
    release.send(())?;
    player.shutdown(true);
    assert!(player.status().error.is_none());
    Ok(())
}
