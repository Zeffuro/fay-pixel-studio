use anyhow::Result;
use pixel_core::{
    Canvas, Keyframe, Layer, PreparedScene, Registry, Scene, SceneUpdate, Source, Transition,
    TransitionStyle,
};
use pixel_outputs::Panel;
use pixel_show::{Project, playback::SlotPlan, sample_temporary};
use serde_json::json;

struct Ink([u8; 4], bool);
impl Source for Ink {
    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        pixels.fill(self.0);
        if self.1 {
            pixels[0][1] = ms as u8;
        }
    }
    fn animated(&self) -> bool {
        self.1
    }
    fn always_opaque(&self) -> bool {
        self.0[3] == 255
    }
    fn requires_live_input(&self) -> bool {
        self.1
    }
    fn panel_program(&self) -> Option<pixel_core::PanelProgram> {
        Some(pixel_core::PanelProgram::Stopwatch)
    }
    fn loop_duration_ms(&self) -> Option<u64> {
        Some(200)
    }
}

fn registry() -> Registry {
    let mut reg = Registry::default();
    reg.bind_private("ink", |v, _| {
        Ok(Box::new(Ink(serde_json::from_value(v.clone())?, false)))
    })
    .unwrap();
    reg.bind_private("clock", |_, _| Ok(Box::new(Ink([20, 0, 0, 255], true))))
        .unwrap();
    reg
}

fn blank(name: &str) -> Scene {
    Scene {
        name: name.into(),
        layers: vec![],
    }
}

fn swatch(rgba: [u8; 4]) -> Scene {
    Scene {
        name: format!("{rgba:?}"),
        layers: vec![Layer::new("ink", json!(rgba))],
    }
}

fn pixels(scene: &PreparedScene, ms: u64) -> Vec<[u8; 3]> {
    let mut canvas = Canvas::default();
    scene.render(ms, &mut canvas);
    canvas.rgb
}

#[test]
fn linked_scene_preserves_alpha_snapshots_and_dynamic_input() -> Result<()> {
    let reg = registry();
    let mut doc = Project::default();
    doc.panels[0] = Panel::new("one", 0, 3, 1);
    let nested = doc.insert_scene(swatch([240, 0, 0, 128]));
    let parent = doc.add_scene(swatch([0, 0, 200, 255]), 2000);
    doc.add_component(&parent, &nested)?;
    let link = &mut doc.scenes.get_mut(&parent).unwrap().layers[1];
    link.origin = [1, 0];
    link.opacity = 50;
    let snapshot = doc.resolved_scene(&parent)?.into_owned();
    assert!(doc.matches_snapshot(&parent, &snapshot));
    let prepared = doc.prepare(&reg, &parent)?;
    assert!(!prepared.animated());
    assert_eq!(
        pixels(&prepared, 0),
        [[0, 0, 200], [60, 0, 150], [60, 0, 150]]
    );
    let serialized = serde_json::to_string(&doc)?;
    assert!(!serialized.contains("\"component\""));
    let saved: Project = serde_json::from_str(&serialized)?;
    assert_eq!(doc, saved);
    assert!(doc.same_scene(&parent, &saved));
    doc.scenes.get_mut(&nested).unwrap().layers[0].kind = "clock".into();
    assert!(!doc.same_scene(&parent, &saved));
    assert!(!doc.matches_snapshot(&parent, &snapshot));
    let active = doc.prepare(&reg, &parent)?;
    assert!(active.requires_live_input());
    assert_eq!(
        active.contributing_kinds().collect::<Vec<_>>(),
        ["ink", "clock"]
    );
    assert_ne!(pixels(&active, 0), pixels(&active, 100));
    assert_eq!(
        pixels(&snapshot.prepare(&reg, (3, 1))?, 0),
        pixels(&prepared, 0)
    );
    Ok(())
}

#[test]
fn links_reject_cycles_missing_scenes_embedded_payloads_and_excessive_expansion() -> Result<()> {
    let mut doc = Project::default();
    let a = doc.insert_scene(blank("A"));
    let b = doc.insert_scene(blank("B"));
    doc.add_component(&a, &b)?;
    let original = doc.clone();
    for target in [&a[..], &b, "missing"] {
        assert!(doc.add_component(&b, target).is_err());
        assert_eq!(doc, original);
    }
    let link = doc.scenes[&a].layers[0].clone();
    doc.scenes.get_mut(&b).unwrap().layers.push(link);
    assert!(doc.validate().is_err());
    assert!(doc.prepare(&registry(), &a).is_err());
    doc = original.clone();
    doc.scenes.get_mut(&a).unwrap().layers[0].component = Some(Box::new(blank("Detached")));
    assert!(doc.validate().is_err());
    doc = original;
    let mut root = a.clone();
    for _ in 2..Scene::MAX_DEPTH {
        let parent = doc.insert_scene(blank("new"));
        doc.add_component(&parent, &root)?;
        root = parent;
    }
    let parent = doc.insert_scene(blank("new"));
    assert!(doc.add_component(&parent, &root).is_err());
    let link = doc.scenes[&a].layers[0].clone();
    doc.scenes.get_mut(&a).unwrap().layers = vec![link; 128];
    doc.scenes.get_mut(&b).unwrap().layers = vec![Layer::default(); 9];
    assert!(doc.validate().is_err());
    Ok(())
}

#[test]
fn keyframes_interpolate_and_repeat_without_native_or_loop_bypass() -> Result<()> {
    let mut scene = swatch([255, 0, 0, 255]);
    scene.layers[0].size = Some((1, 1));
    let mut prepared = scene.prepare(&registry(), (5, 1))?;
    assert_eq!(prepared.loop_duration_ms(), Some(200));
    let key = Keyframe {
        ms: 1000,
        offset: [4, 0],
        rotation: 360.,
        opacity: 50,
        color: Some([0, 0, 255]),
    };
    scene.layers[0].animation.keys.push(key);
    assert_eq!(
        prepared.update_transforms(&scene)?,
        SceneUpdate::Transformed
    );
    assert!(prepared.animated());
    assert!(prepared.holds_last_frame());
    assert_eq!(prepared.suggested_duration_ms(), Some(1000));
    assert_eq!(prepared.loop_duration_ms(), None);
    assert_eq!(pixels(&prepared, 0)[0], [255, 0, 0]);
    assert_eq!(pixels(&prepared, 500)[2], [95, 0, 96]);
    assert_eq!(pixels(&prepared, 500)[0], [0; 3]);
    assert_eq!(pixels(&prepared, 2000)[4], [0, 0, 127]);
    scene.layers[0].animation.repeat = true;
    scene.layers[0].tempo = 200;
    prepared.update_transforms(&scene)?;
    assert_eq!(pixels(&prepared, 750), pixels(&prepared, 250));
    scene.layers[0].animation.keys.push(key);
    assert!(prepared.update_transforms(&scene).is_err());
    assert!(scene.prepare(&registry(), (5, 1)).is_err());
    Ok(())
}

#[test]
fn keyframe_rotation_and_transparency_reveal_the_underlying_live_layer() -> Result<()> {
    let mut scene = swatch([255, 0, 0, 255]);
    scene.layers.insert(0, Layer::new("clock", json!({})));
    let mut prepared = scene.prepare(&registry(), (3, 1))?;
    assert!(!prepared.requires_live_input());
    scene.layers[1].animation.keys.push(Keyframe {
        ms: 500,
        rotation: 90.,
        ..Default::default()
    });
    prepared.update_transforms(&scene)?;
    assert!(prepared.requires_live_input());
    assert_eq!(
        pixels(&prepared, 500),
        [[20, 244, 0], [255, 0, 0], [20, 0, 0]]
    );
    let mut full = scene.clone();
    full.layers.remove(0);
    assert!(full.prepare(&registry(), (3, 1))?.panel_program().is_none());
    Ok(())
}

#[test]
fn playlist_transitions_preserve_timing_seeks_clipping_and_live_paint() -> Result<()> {
    let reg = registry();
    let mut doc = Project::default();
    doc.panels[0] = Panel::new("one", 0, 4, 1);
    doc.add_scene(swatch([200, 0, 0, 255]), 1000);
    let second = doc.add_scene(swatch([0, 0, 100, 255]), 1000);
    doc.playlist_mut().transition = Transition {
        style: TransitionStyle::Fade,
        duration_ms: 500,
    };
    let sequence = doc.sequence()?;
    assert_eq!(sequence.duration_ms(), 2000);
    assert!(
        doc.prepare_clip(&reg, &sequence, 0)?
            .panel_program()
            .is_some()
    );
    let scene = doc.prepare_clip(&reg, &sequence, 1)?;
    assert!(scene.panel_program().is_none());
    assert!(scene.holds_last_frame());
    assert!(scene.animated());
    assert_eq!(pixels(&scene, 0)[0], [200, 0, 0]);
    assert_eq!(pixels(&scene, 250)[0], [100, 0, 50]);
    assert_eq!(pixels(&scene, 500)[0], [0, 0, 100]);
    let frames = sample_temporary(&scene, &doc.wall()?, 250, 750)?;
    assert_eq!(frames[0].0.pixels[0], [50, 0, 25]);
    assert_eq!(frames.iter().map(|(_, dt)| dt).sum::<u16>(), 75);
    doc.playlist_mut().looped = true;
    doc.playlist_mut().transition.style = TransitionStyle::Wipe;
    assert!(SlotPlan::recall(vec![1, 2]).check(&doc).is_err());
    let scene = doc.prepare_clip(&reg, &doc.sequence()?, 0)?;
    assert_eq!(
        pixels(&scene, 250),
        [[200, 0, 0], [200, 0, 0], [0, 0, 100], [0, 0, 100]]
    );
    doc.playlist_mut().transition.duration_ms = u64::MAX;
    let scene = doc.prepare_clip(&reg, &sequence, 1)?;
    assert_eq!(pixels(&scene, 950), vec![[0, 0, 100]; 4]);
    doc.scenes.get_mut(&second).unwrap().layers[0].kind = "clock".into();
    let live = doc.prepare_clip(&reg, &sequence, 1)?;
    assert!(live.requires_live_input());
    assert_ne!(pixels(&live, 600), pixels(&live, 700));
    assert!(sample_temporary(&live, &doc.wall()?, 0, 1000).is_err());
    Ok(())
}

#[test]
fn dissolve_is_repeatable_monotonic_and_spatially_mixed() {
    let previous = vec![[255; 3]; 1024];
    let transition = Transition {
        style: TransitionStyle::Dissolve,
        duration_ms: 500,
    };
    let frame = |ms| {
        let mut next = vec![[0; 3]; 1024];
        transition.apply(ms, 64, &previous, &mut next);
        next
    };
    assert_eq!(frame(0), previous);
    let middle = frame(250);
    assert_eq!(frame(250), middle);
    let count = middle.iter().filter(|&&p| p == [0; 3]).count();
    assert!((400..620).contains(&count));
    assert!(middle.iter().zip(frame(400)).all(|(a, b)| *a >= b));
    assert_eq!(frame(500), vec![[0; 3]; 1024]);
}
