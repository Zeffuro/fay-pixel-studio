#![forbid(unsafe_code)]
mod components;
pub use components::SceneIntro;
mod library;
pub use library::SceneLibrary;
pub mod migration;
pub mod playback;
pub mod schedule;

use anyhow::{Context, Result, ensure};
use pixel_core::{Canvas, Layer, PreparedScene, Registry, Scene, validate_size};
use pixel_outputs::{Panel, Wall, WireFrame};
use pixel_timeline::{Cue, Playlist, Sequence, Target, compile};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

const MAX_PROJECT_BYTES: u64 = 8 * 1024 * 1024;
pub const MANIFEST: &str = "project.pixelproject";

pub fn manifest(path: &Path) -> PathBuf {
    if !path.is_dir() {
        return path.to_owned();
    }
    let standard = path.join(MANIFEST);
    if matches!(standard.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        && path.join("project.json").is_file()
    {
        return path.join("project.json");
    }
    standard
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub panels: Vec<Panel>,
    pub scenes: BTreeMap<String, Scene>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scene_order: Vec<String>,
    #[serde(default, skip_serializing_if = "SceneLibrary::is_empty")]
    pub scene_library: SceneLibrary,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pixel_library: Arc<BTreeMap<String, Arc<str>>>,
    pub playlists: BTreeMap<String, Playlist>,
    pub selected: String,
    #[serde(default, skip_serializing_if = "schedule::Schedule::is_default")]
    pub schedule: schedule::Schedule,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            version: 1,
            panels: vec![Panel::new("one", 0, 64, 16)],
            scenes: BTreeMap::new(),
            scene_order: Vec::new(),
            scene_library: Default::default(),
            pixel_library: Default::default(),
            playlists: BTreeMap::from([("Main".into(), Playlist::default())]),
            selected: "Main".into(),
            schedule: Default::default(),
        }
    }
}

impl Project {
    pub fn same_show(&self, other: &Self) -> bool {
        let Self {
            version,
            panels,
            scenes,
            scene_order: _,
            scene_library: _,
            pixel_library: _,
            playlists,
            selected,
            schedule: _,
        } = self;
        version == &other.version
            && panels == &other.panels
            && scenes == &other.scenes
            && playlists == &other.playlists
            && selected == &other.selected
    }

    pub fn scene_ids(&self) -> Vec<&str> {
        if self.scene_order.is_empty() {
            let linked: HashSet<_> = self
                .playlists
                .values()
                .flat_map(|list| &list.items)
                .filter_map(|cue| match &cue.target {
                    Target::Scene(id) => Some(id.as_str()),
                    Target::Playlist(_) => None,
                })
                .collect();
            let mut ids: Vec<_> = self.scenes.keys().map(String::as_str).collect();
            ids.sort_by_key(|id| linked.contains(id));
            return ids;
        }
        let mut seen = HashSet::new();
        self.scene_order
            .iter()
            .filter(|id| self.scenes.contains_key(*id))
            .chain(self.scenes.keys())
            .map(String::as_str)
            .filter(|id| seen.insert(*id))
            .collect()
    }

    fn valid_sprite_name(name: &str) -> bool {
        !name.is_empty()
            && name.trim() == name
            && !name.contains(char::is_control)
            && name.chars().nth(96).is_none()
    }

    pub fn save_sprite(&mut self, name: &str, data: String) -> Result<String> {
        let base: String = name.trim().chars().take(80).collect();
        let base = base.trim_end();
        ensure!(Self::valid_sprite_name(base), "Invalid sprite name");
        let mut label = base.to_owned();
        let mut n = 2;
        while self.pixel_library.contains_key(&label) {
            label = format!("{base} ({n})");
            n += 1;
        }
        let previous = self.pixel_library.clone();
        Arc::make_mut(&mut self.pixel_library).insert(label.clone(), data.into());
        if !self.fits_project_file() {
            self.pixel_library = previous;
            anyhow::bail!("Project too large");
        }
        Ok(label)
    }

    pub fn wall(&self) -> Result<Wall> {
        let wall = Wall::new(self.panels.clone()).map_err(anyhow::Error::msg)?;
        validate_size(wall.size())?;
        Ok(wall)
    }
    pub fn playlist(&self) -> &Playlist {
        &self.playlists[&self.selected]
    }
    pub fn playlist_mut(&mut self) -> &mut Playlist {
        self.playlists.get_mut(&self.selected).unwrap()
    }
    pub fn insert_scene(&mut self, scene: Scene) -> String {
        let mut serial = self.scenes.len() + 1;
        while self.scenes.contains_key(&format!("scene-{serial}"))
            || self.schedule.references(&format!("scene-{serial}"))
        {
            serial += 1
        }
        let id = format!("scene-{serial}");
        self.scene_library.forget(&id);
        if !self.scene_order.is_empty() {
            self.scene_order.push(id.clone());
        }
        self.scenes.insert(id.clone(), scene);
        id
    }
    pub fn add_scene(&mut self, scene: Scene, ms: u64) -> String {
        let id = self.insert_scene(scene);
        self.playlist_mut().items.push(Cue {
            target: Target::Scene(id.clone()),
            duration_ms: ms,
        });
        id
    }
    pub fn media_scene(path: &Path) -> Scene {
        let layer = Layer::new(
            "media",
            serde_json::json!({"path": path, "repeat": true, "fit": "fit"}),
        );
        Scene {
            name: path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
            layers: vec![layer],
        }
    }
    pub fn add_media(&mut self, path: &Path) {
        self.add_scene(Self::media_scene(path), 8000);
    }
    pub fn sequence(&self) -> Result<Sequence> {
        let sequence = compile(&self.playlists, &self.selected)?;
        for clip in sequence.items() {
            ensure!(
                self.scenes.contains_key(&clip.scene_id),
                "Missing scene {}",
                clip.scene_id
            );
        }
        Ok(sequence)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(self.version == 1, "Unknown project version");
        self.scene_library.validate(&self.scenes)?;
        ensure!(
            self.pixel_library
                .keys()
                .all(|name| Self::valid_sprite_name(name)),
            "Invalid sprite name"
        );
        ensure!(
            self.playlists.contains_key(&self.selected),
            "Missing active playlist"
        );
        self.wall()?;
        self.validate_components()?;
        for (id, list) in &self.playlists {
            for item in &list.items {
                if let Target::Scene(scene) = &item.target {
                    ensure!(self.scenes.contains_key(scene), "Missing scene {scene}");
                }
            }
            compile(&self.playlists, id)?;
        }
        Ok(())
    }
    pub fn load(path: &Path) -> Result<Self> {
        let metadata = fs::metadata(path)?;
        ensure!(metadata.is_file(), "Expected a regular project file");
        ensure!(metadata.len() <= MAX_PROJECT_BYTES, "Project too large");
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(MAX_PROJECT_BYTES + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= MAX_PROJECT_BYTES, "Project too large");
        let mut doc: Self = serde_json::from_slice(&bytes)?;
        doc.validate()?;
        if !doc.scene_order.is_empty() {
            doc.scene_order = doc.scene_ids().into_iter().map(str::to_owned).collect();
        }
        let base = std::path::absolute(path)?
            .parent()
            .context("No project directory")?
            .to_owned();
        for layer in doc.scenes.values_mut().flat_map(|s| &mut s.layers) {
            if matches!(layer.kind.as_str(), "media" | "text")
                && let Some(file) = layer.settings["path"].as_str()
                && !file.is_empty()
            {
                layer.settings["path"] = base.join(file).to_string_lossy().to_string().into();
            }
        }
        Ok(doc)
    }
    pub fn fits_project_file(&self) -> bool {
        serde_json::to_vec_pretty(self).is_ok_and(|bytes| bytes.len() as u64 <= MAX_PROJECT_BYTES)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let mut doc = self.clone();
        let full = std::path::absolute(path)?;
        let base = full.parent().context("No project directory")?;
        for layer in doc.scenes.values_mut().flat_map(|s| &mut s.layers) {
            if matches!(layer.kind.as_str(), "media" | "text")
                && let Some(file) = layer.settings["path"].as_str()
                && !file.is_empty()
                && let Ok(relative) = Path::new(file).strip_prefix(base)
            {
                layer.settings["path"] = relative.to_string_lossy().replace('\\', "/").into();
            }
        }
        let bytes = serde_json::to_vec_pretty(&doc)?;
        ensure!(bytes.len() as u64 <= MAX_PROJECT_BYTES, "Project too large");
        atomic_write(path, &bytes)
    }
    pub fn prepare(&self, reg: &Registry, id: &str) -> Result<PreparedScene> {
        self.resolved_scene(id)?.prepare(reg, self.wall()?.size())
    }
}

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    let mut tmp = PathBuf::from(path);
    tmp.add_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| -> Result<()> {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

/// Materialize a short clip at 20 Hz. Delays are in centiseconds, as on the panel.
pub fn sample(
    scene: &PreparedScene,
    wall: &Wall,
    duration_ms: u64,
) -> Result<Vec<(WireFrame, u16)>> {
    sample_from(scene, wall, 0, duration_ms)
}

pub fn sample_temporary(
    scene: &PreparedScene,
    wall: &Wall,
    start_ms: u64,
    duration_ms: u64,
) -> Result<Vec<(WireFrame, u16)>> {
    ensure!(
        start_ms.checked_add(duration_ms).is_some(),
        "Clip time overflow"
    );
    let mut frames = sample_from(scene, wall, start_ms, duration_ms)?;
    if scene.holds_last_frame() {
        // A ticker may clear its last column between the final 50 ms sample and cue end.
        let mut canvas = Canvas::default();
        scene.render(start_ms + duration_ms - 1, &mut canvas);
        let end = wall
            .split(&canvas.rgb)
            .map_err(anyhow::Error::msg)?
            .remove(0);
        if let Some((frame, ticks)) = frames.last_mut()
            && *frame != end
        {
            if *ticks == 1 {
                *frame = end;
            } else {
                *ticks -= 1;
                frames.push((end, 1));
            }
        }
    }
    Ok(frames)
}

fn sample_from(
    scene: &PreparedScene,
    wall: &Wall,
    start_ms: u64,
    duration_ms: u64,
) -> Result<Vec<(WireFrame, u16)>> {
    ensure!(
        !scene.requires_live_input(),
        "Source requires live playback"
    );
    ensure!(
        wall.panels().len() == 1 && wall.size() == scene.size(),
        "Clip requires a single matching panel"
    );
    ensure!(
        (10..=10000).contains(&duration_ms)
            && u64::from(wall.size().0) * u64::from(wall.size().1) <= 16384,
        "Use live playback"
    );
    let mut canvas = Canvas::default();
    let mut frames: Vec<(WireFrame, u16)> = Vec::new();
    let end = duration_ms.div_ceil(10) as u16;
    for tick in (0..end).step_by(5) {
        scene.render(start_ms + u64::from(tick) * 10, &mut canvas);
        let wire = wall
            .split(&canvas.rgb)
            .map_err(anyhow::Error::msg)?
            .remove(0);
        let delay = (end - tick).min(5);
        if let Some((last, total)) = frames.last_mut()
            && *last == wire
        {
            *total += delay;
        } else {
            frames.push((wire, delay))
        }
    }
    Ok(frames)
}
