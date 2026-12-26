use crate::Project;
use anyhow::{Context, Result, ensure};
use pixel_core::{Canvas, Layer, PreparedScene, Registry, Scene, Transition};
use pixel_timeline::Sequence;
use std::{borrow::Cow, collections::HashMap};

#[derive(Clone, Copy)]
struct Cost {
    layers: usize,
    bytes: usize,
    depth: usize,
}

impl Project {
    pub fn component_users<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a str> {
        self.scenes.values().filter_map(move |scene| {
            scene
                .layers
                .iter()
                .any(|l| l.component_id() == Some(id))
                .then_some(scene.name.as_str())
        })
    }

    pub fn validate_components(&self) -> Result<()> {
        let mut costs = HashMap::new();
        for (id, scene) in &self.scenes {
            for layer in &scene.layers {
                ensure!(
                    layer.component.is_none(),
                    "Embedded scenes are only valid in detached snapshots"
                );
                layer.animation.validate()?;
            }
            if scene.layers.iter().any(|l| l.kind == "scene") {
                self.component_cost(id, &mut costs, &mut Vec::new())?;
            }
        }
        Ok(())
    }

    fn component_cost<'a>(
        &'a self,
        id: &'a str,
        costs: &mut HashMap<&'a str, Cost>,
        path: &mut Vec<&'a str>,
    ) -> Result<Cost> {
        if let Some(cost) = costs.get(id) {
            return Ok(*cost);
        }
        ensure!(path.len() < Scene::MAX_DEPTH, "Too many scene levels");
        ensure!(!path.contains(&id), "Circular scene reference: {id}");
        let scene = self
            .scenes
            .get(id)
            .with_context(|| format!("Missing scene {id}"))?;
        let mut cost = Cost {
            layers: scene.layers.len(),
            bytes: serde_json::to_vec(scene)?.len(),
            depth: 1,
        };
        path.push(id);
        for layer in scene.layers.iter().filter(|l| l.kind == "scene") {
            let child = self.component_cost(
                layer.component_id().context("Missing scene ID")?,
                costs,
                path,
            )?;
            cost.layers += child.layers;
            cost.bytes += child.bytes;
            cost.depth = cost.depth.max(1 + child.depth);
            ensure!(
                cost.depth <= Scene::MAX_DEPTH
                    && cost.layers <= 1024
                    && cost.bytes <= 16 * 1024 * 1024,
                "Nested scene exceeds the rendering budget"
            );
        }
        path.pop();
        costs.insert(id, cost);
        Ok(cost)
    }

    pub fn same_scene(&self, id: &str, other: &Project) -> bool {
        fn compare(a: &Project, b: &Project, id: &str, depth: usize) -> bool {
            let Some((left, right)) = a.scenes.get(id).zip(b.scenes.get(id)) else {
                return false;
            };
            depth < Scene::MAX_DEPTH
                && left.same_content(right)
                && left
                    .layers
                    .iter()
                    .filter_map(Layer::component_id)
                    .all(|child| compare(a, b, child, depth + 1))
        }
        compare(self, other, id, 0)
    }

    pub fn matches_snapshot(&self, id: &str, snapshot: &Scene) -> bool {
        let Some(scene) = self.scenes.get(id) else {
            return false;
        };
        scene.same_properties(snapshot)
            && snapshot.layers.iter().all(|l| {
                l.component_id().is_none_or(|child| {
                    l.component
                        .as_ref()
                        .is_some_and(|s| self.matches_snapshot(child, s))
                })
            })
    }

    pub fn resolved_scene<'a>(&'a self, id: &str) -> Result<Cow<'a, Scene>> {
        let scene = self
            .scenes
            .get(id)
            .with_context(|| format!("Missing scene {id}"))?;
        if !scene.layers.iter().any(|l| l.kind == "scene") {
            return Ok(Cow::Borrowed(scene));
        }
        self.component_cost(id, &mut HashMap::new(), &mut Vec::new())?;
        Ok(Cow::Owned(self.snapshot_scene(scene)))
    }

    fn snapshot_scene(&self, scene: &Scene) -> Scene {
        let mut snapshot = scene.clone();
        for layer in &mut snapshot.layers {
            if let Some(id) = layer.component_id() {
                layer.component = Some(Box::new(self.snapshot_scene(&self.scenes[id])));
            }
        }
        snapshot
    }

    pub fn add_component(&mut self, parent: &str, child: &str) -> Result<()> {
        let scene = self.scenes.get_mut(parent).context("Scene missing")?;
        ensure!(scene.layers.len() < Scene::MAX_LAYERS, "Too many layers");
        scene
            .layers
            .push(Layer::new("scene", serde_json::json!({"id":child})));
        if let Err(e) = self.validate_components() {
            self.scenes.get_mut(parent).unwrap().layers.pop();
            return Err(e);
        }
        Ok(())
    }

    pub fn transition_before(
        &self,
        sequence: &Sequence,
        index: usize,
    ) -> Result<Option<SceneIntro>> {
        let mut transition = self.playlist().transition;
        let items = sequence.items();
        if !transition.active() || items.len() < 2 || (index == 0 && !sequence.looped()) {
            return Ok(None);
        }
        let current = items.get(index).context("Missing cue")?;
        let previous = &items[index.checked_sub(1).unwrap_or(items.len() - 1)];
        transition.duration_ms = transition
            .duration_ms
            .min(current.duration_ms.saturating_sub(50));
        if !transition.active() {
            return Ok(None);
        }
        Ok(Some(SceneIntro {
            transition,
            scene: self.resolved_scene(&previous.scene_id)?.into_owned(),
            end: previous.duration_ms.saturating_sub(1),
        }))
    }

    pub fn prepare_clip(
        &self,
        registry: &Registry,
        sequence: &Sequence,
        index: usize,
    ) -> Result<PreparedScene> {
        self.prepare_clip_at(registry, sequence, index, 0)
    }

    pub(crate) fn prepare_clip_at(
        &self,
        registry: &Registry,
        sequence: &Sequence,
        index: usize,
        elapsed: u64,
    ) -> Result<PreparedScene> {
        let scene = &sequence.items().get(index).context("Missing cue")?.scene_id;
        let mut current = self.prepare(registry, scene)?;
        if let Some(intro) = self.transition_before(sequence, index)?
            && elapsed < intro.transition.duration_ms.min(10_000)
        {
            intro.apply(registry, &mut current)?;
        }
        Ok(current)
    }
}

pub struct SceneIntro {
    transition: Transition,
    scene: Scene,
    end: u64,
}

impl SceneIntro {
    pub fn apply(self, registry: &Registry, current: &mut PreparedScene) -> Result<()> {
        let mut previous = self.scene.prepare(registry, current.size())?;
        previous.begin_cue();
        let mut canvas = Canvas::default();
        previous.render(self.end, &mut canvas);
        current.transition_from(self.transition, canvas.rgb)
    }
}
