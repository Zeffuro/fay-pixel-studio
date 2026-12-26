use anyhow::{Result, anyhow, bail};
use pixel_core::{Canvas, PreparedScene, Registry, Scene, SceneUpdate};
use pixel_show::{Project, playback::Snapshot};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender, SyncSender, TryRecvError, TrySendError},
    },
    thread,
    time::Instant,
};

type Loaded = (Scene, Result<PreparedScene>);

struct Job {
    scene: Scene,
    size: (u32, u32),
    reply: Sender<Loaded>,
    intro: Option<pixel_show::SceneIntro>,
}

pub(super) struct Renderer {
    worker: SyncSender<Job>,
    selection: Option<Selection>,
    resolved: Option<Scene>,
    canvas: Canvas,
}

#[derive(Default)]
struct Selection {
    id: String,
    size: (u32, u32),
    started: Option<Instant>,
    prepared: Option<PreparedScene>,
    pending: Option<Receiver<Loaded>>,
    failed: Option<(Scene, String)>,
    snapshot: Snapshot,
}

impl Renderer {
    pub(super) fn new(reg: Arc<Registry>) -> Self {
        let (worker, requests) = mpsc::sync_channel::<Job>(1);
        thread::spawn(move || {
            for Job {
                scene,
                size,
                reply,
                intro,
            } in requests
            {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    let mut prepared = scene.prepare(&reg, size)?;
                    if let Some(intro) = intro {
                        intro.apply(&reg, &mut prepared)?;
                    }
                    Ok(prepared)
                }))
                .unwrap_or_else(|_| Err(anyhow!("Preview source panicked")));
                let _ = reply.send((scene, result));
            }
        });
        Self {
            worker,
            selection: None,
            resolved: None,
            canvas: Canvas::default(),
        }
    }

    pub(super) fn clear(&mut self) {
        self.selection = None;
        self.resolved = None;
    }

    pub(super) fn frame(
        &mut self,
        doc: &Project,
        id: &str,
        duration: u64,
    ) -> Result<Option<Snapshot>> {
        self.frame_at(doc, id, duration, Instant::now())
    }

    pub(super) fn frame_at(
        &mut self,
        doc: &Project,
        id: &str,
        duration: u64,
        now: Instant,
    ) -> Result<Option<Snapshot>> {
        self.render(doc, id, duration, now, None)
    }

    pub(super) fn render(
        &mut self,
        doc: &Project,
        id: &str,
        duration: u64,
        now: Instant,
        cue: Option<(&pixel_timeline::Sequence, usize)>,
    ) -> Result<Option<Snapshot>> {
        let size = doc.wall()?.size();
        if self
            .selection
            .as_ref()
            .is_some_and(|s| s.id != id || s.size != size)
        {
            self.clear();
        }
        if self
            .resolved
            .as_ref()
            .is_some_and(|s| !doc.matches_snapshot(id, s))
        {
            self.resolved = None;
        }
        let scene = match &mut self.resolved {
            Some(scene) => &*scene,
            None => match doc.resolved_scene(id)? {
                std::borrow::Cow::Borrowed(scene) => scene,
                std::borrow::Cow::Owned(scene) => self.resolved.insert(scene),
            },
        };
        let selected = self.selection.get_or_insert_with(|| Selection {
            id: id.into(),
            size,
            ..Default::default()
        });
        let update = selected.refresh(scene, &self.worker, || match cue {
            Some((sequence, index)) => doc.transition_before(sequence, index),
            None => Ok(None),
        })?;
        let snapshot = &mut selected.snapshot;
        if update == SceneUpdate::NeedsPreparation {
            snapshot.playing = true;
            return Ok((!snapshot.frame.is_empty()).then(|| snapshot.clone()));
        }

        let prepared = selected.prepared.as_ref().unwrap();
        let started = *selected.started.get_or_insert(now);
        let duration = duration.clamp(100, 3_600_000);
        let elapsed = now.duration_since(started).as_millis() as u64 % duration;
        snapshot.scene.clone_from(&scene.name);
        snapshot.size = size;
        snapshot.duration_ms = duration;
        let render = catch_unwind(AssertUnwindSafe(|| {
            snapshot.playing = prepared.animated() || prepared.requires_live_input();
            if update == SceneUpdate::Transformed
                || (snapshot.playing && elapsed != snapshot.elapsed_ms)
            {
                prepared.render(elapsed, &mut self.canvas);
                if self.canvas.rgb != *snapshot.frame {
                    snapshot.frame = Arc::new(std::mem::take(&mut self.canvas.rgb));
                }
            }
        }));
        if render.is_err() {
            selected.prepared = None;
            selected.failed = Some((scene.clone(), "Preview source panicked".into()));
            bail!("Preview source panicked");
        }
        snapshot.elapsed_ms = elapsed;
        Ok(Some(snapshot.clone()))
    }
}

impl Selection {
    fn refresh(
        &mut self,
        scene: &Scene,
        worker: &SyncSender<Job>,
        intro: impl FnOnce() -> Result<Option<pixel_show::SceneIntro>>,
    ) -> Result<SceneUpdate> {
        if let Some(prepared) = &mut self.prepared {
            let update = prepared.update_transforms(scene)?;
            if update != SceneUpdate::NeedsPreparation {
                self.pending = None;
                self.failed = None;
                return Ok(update);
            }
        }
        if let Some((failed, message)) = &self.failed
            && failed == scene
        {
            bail!("{message}");
        }

        if let Some(pending) = &self.pending {
            let (requested, result) = match pending.try_recv() {
                Ok(loaded) => loaded,
                Err(TryRecvError::Empty) => return Ok(SceneUpdate::NeedsPreparation),
                Err(TryRecvError::Disconnected) => bail!("Preview worker stopped"),
            };
            self.pending = None;
            match result {
                Ok(mut prepared) => {
                    if prepared.update_transforms(scene)? != SceneUpdate::NeedsPreparation {
                        self.prepared = Some(prepared);
                        self.snapshot.source_kinds =
                            Arc::new(scene.visible_kinds().map(str::to_owned).collect());
                        return Ok(SceneUpdate::Transformed);
                    }
                }
                Err(error) if requested == *scene => {
                    self.failed = Some((requested, format!("{error:#}")));
                    bail!("{error:#}");
                }
                Err(_) => {}
            }
        }
        self.failed = None;
        let (reply, pending) = mpsc::channel();
        match worker.try_send(Job {
            scene: scene.clone(),
            size: self.size,
            intro: intro()?,
            reply,
        }) {
            Ok(()) => self.pending = Some(pending),
            Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Disconnected(_)) => bail!("Preview worker stopped"),
        }
        Ok(SceneUpdate::NeedsPreparation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_core::Layer;
    use serde_json::json;
    use std::{path::Path, sync::Mutex, time::Duration};

    fn wait(mut poll: impl FnMut() -> Result<Option<Snapshot>>) -> Result<Snapshot> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(frame) = poll()? {
                return Ok(frame);
            }
            assert!(Instant::now() < deadline, "Preview did not finish loading");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn dragging_over_an_animated_gif_keeps_its_clock_and_never_blanks() -> Result<()> {
        let reg = Arc::new(crate::test_ui::registry());
        let mut renderer = Renderer::new(reg.clone());
        let mut doc = Project::default();
        let mut scene =
            Project::media_scene(Path::new("../../projects/north-pole/01 Winter Village.gif"));
        scene.layers.push(Layer {
            size: Some((4, 4)),
            ..Layer::new("solid", json!({"color": [255, 0, 0]}))
        });
        let id = doc.add_scene(scene, 8000);
        let start = Instant::now();
        let first = wait(|| renderer.frame_at(&doc, &id, 8000, start))?;
        assert!(first.playing);
        assert_eq!(*first.source_kinds, ["media", "solid"]);
        let mut expected = Canvas::default();
        let mut changed = false;
        for i in 1..=24 {
            let top = &mut doc.scenes.get_mut(&id).unwrap().layers[1];
            top.origin = [i, 1];
            top.crop = [0, 0, i as u32 % 2, 0];
            top.flip[0] = i % 2 == 0;
            let time = Duration::from_millis(i as u64 * 350);
            let frame = renderer.frame_at(&doc, &id, 8000, start + time)?.unwrap();
            let ms = time.as_millis() as u64 % 8000;
            assert_eq!(frame.elapsed_ms, ms);
            doc.prepare(&reg, &id)?.render(ms, &mut expected);
            assert_eq!(*frame.frame, expected.rgb);
            assert_eq!(frame.frame[64 + i as usize], [255, 0, 0]);
            changed |= first.frame[320..] != frame.frame[320..];
        }
        assert!(changed);
        Ok(())
    }

    #[test]
    fn rebuilds_coalesce_keep_black_and_ignore_superseded_errors() -> Result<()> {
        let mut reg = crate::test_ui::registry();
        let (release, gate) = mpsc::channel();
        let gate = Mutex::new(gate);
        let ui = thread::current().id();
        reg.bind_private("slow", move |_, _| {
            assert_ne!(thread::current().id(), ui);
            gate.lock().unwrap().recv_timeout(Duration::from_secs(5))?;
            bail!("Stale failure")
        })?;
        let mut renderer = Renderer::new(Arc::new(reg));
        let mut doc = Project::default();
        let id = doc.add_scene(
            Scene {
                name: "Black".into(),
                layers: vec![Layer::new("solid", json!({"color": [0, 0, 0]}))],
            },
            8000,
        );
        let first = wait(|| renderer.frame(&doc, &id, 8000))?;
        assert!(!first.playing);
        assert_eq!(*first.frame, vec![[0; 3]; 1024]);
        doc.scenes.get_mut(&id).unwrap().layers[0].kind = "slow".into();
        assert!(renderer.frame(&doc, &id, 8000)?.unwrap().playing);
        for r in 1..=20 {
            doc.scenes.get_mut(&id).unwrap().layers[0] =
                Layer::new("solid", json!({"color": [r, 0, 0]}));
            let pending = renderer.frame(&doc, &id, 8000)?.unwrap();
            assert!(pending.playing);
            assert!(Arc::ptr_eq(&pending.frame, &first.frame));
        }
        release.send(())?;
        let last = wait(|| Ok(renderer.frame(&doc, &id, 8000)?.filter(|s| !s.playing)))?;
        assert_eq!(*last.frame, vec![[20, 0, 0]; 1024]);
        renderer.clear();
        assert!(renderer.frame(&doc, &id, 8000)?.is_none());
        Ok(())
    }

    #[test]
    fn linked_source_edits_invalidate_a_prepared_preview() -> Result<()> {
        let mut renderer = Renderer::new(Arc::new(crate::test_ui::registry()));
        let mut doc = Project::default();
        let child = doc.insert_scene(Scene {
            name: "Child".into(),
            layers: vec![Layer::new("solid", json!({"color":[200,0,0]}))],
        });
        let parent = doc.insert_scene(Scene {
            name: "Parent".into(),
            layers: vec![],
        });
        doc.add_component(&parent, &child)?;
        let before = wait(|| renderer.frame(&doc, &parent, 5000))?;
        assert_eq!(before.frame[0], [200, 0, 0]);
        doc.scenes.get_mut(&child).unwrap().layers[0].settings["color"] = json!([0, 0, 100]);
        let after = wait(|| Ok(renderer.frame(&doc, &parent, 5000)?.filter(|s| !s.playing)))?;
        assert_eq!(after.frame[0], [0, 0, 100]);
        assert_eq!(*after.source_kinds, ["solid"]);
        Ok(())
    }

    #[test]
    fn failed_sources_report_the_error_and_a_corrected_scene_recovers() -> Result<()> {
        let mut renderer = Renderer::new(Arc::new(crate::test_ui::registry()));
        let mut doc = Project::default();
        let id = doc.add_scene(
            Scene {
                name: "Broken".into(),
                layers: vec![Layer::new("unknown", json!({}))],
            },
            8000,
        );
        let error = wait(|| renderer.frame(&doc, &id, 8000)).unwrap_err();
        assert!(error.to_string().contains("Missing plugin: unknown"));
        assert!(renderer.frame(&doc, &id, 8000).is_err());
        doc.scenes.get_mut(&id).unwrap().layers[0].kind = "solid".into();
        let frame = wait(|| renderer.frame(&doc, &id, 8000))?;
        assert_eq!(*frame.source_kinds, ["solid"]);
        assert!(!frame.playing);
        Ok(())
    }
}
