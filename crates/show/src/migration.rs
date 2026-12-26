mod layers;

use crate::{MAX_PROJECT_BYTES, Project};
use anyhow::{Context, Result, ensure};
use pixel_core::Scene;
use pixel_outputs::Panel;
use pixel_timeline::{Cue, Playlist, Target};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

pub struct Report {
    pub project: Project,
    pub warnings: Vec<String>,
    pub football_stages: BTreeMap<String, bool>,
}

fn football_stages(root: &Value) -> BTreeMap<String, bool> {
    let stages = &root["football"]["stages"];
    [
        "kickoff",
        "goal",
        "half",
        "final",
        "red",
        "yellow",
        "penalty",
        "corner",
        "offside",
        "substitution",
        "foul",
        "free_kick",
        "var",
        "shot",
        "save",
        "injury",
        "added_time",
        "extra_time",
        "shootout",
        "other",
    ]
    .into_iter()
    .filter_map(|key| Some((key.to_owned(), stages[key].as_bool()?)))
    .collect()
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn number(value: &Value, fallback: f64) -> f64 {
    value
        .as_f64()
        .or_else(|| string(value).trim().parse().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(fallback)
}

fn duration(value: &Value, limit: bool) -> u64 {
    let (fallback, min) = if limit { (0., 0.) } else { (8., 0.1) };
    (1000. * number(value, fallback).clamp(min, 3600.)).round() as u64
}

fn panel(data: &Value, legacy: bool) -> Result<Panel> {
    let size = string(&data[if legacy { "size" } else { "model" }]);
    let (w, h) = match size {
        "64×16" | "64x16" => (64, 16),
        "32×32" | "32x32" | "" => (32, 32),
        _ => anyhow::bail!("Unsupported panel model"),
    };
    let slot = if legacy {
        0
    } else {
        number(&data["slot"], 0.) as u8
    };
    let mut p = Panel::new(format!("panel-{}", slot), slot, w, h);
    if !legacy && let Some(name) = data["name"].as_str() {
        p.name = name.to_owned();
    }
    p.rotation = number(&data["rotation"], 0.).rem_euclid(360.) as u16;
    p.address = string(&data["address"]).trim().to_owned();
    p.brightness = number(&data["brightness"], 50.).round() as u8;
    Ok(p)
}

struct Importer<'a> {
    pixels: fn(&Value) -> Result<String>,
    root: &'a Value,
    base: &'a Path,
    used_media: BTreeSet<PathBuf>,
    used_scenes: BTreeSet<String>,
    scenes: BTreeMap<String, Scene>,
    warnings: Vec<String>,
    budget: usize,
    text_used: bool,
}

impl Importer<'_> {
    fn spend(&mut self, bytes: usize) -> Result<()> {
        self.budget = self
            .budget
            .checked_sub(bytes)
            .context("Imported content exceeds the project size limit")?;
        Ok(())
    }

    fn insert(&mut self, scene: Scene) -> Result<Target> {
        // A short reference can expand to a large independent copy for each cue.
        self.spend(serde_json::to_vec(&scene)?.len())?;
        let id = format!("scene-{}", self.scenes.len() + 1);
        self.scenes.insert(id.clone(), scene);
        Ok(Target::Scene(id))
    }

    fn target(&mut self, src: &Value, at: &str) -> Result<Option<Target>> {
        self.spend(64)?;
        let value = string(&src["value"]);
        let kind = string(&src["kind"]);
        if kind == "playlist" {
            return Ok(Some(Target::Playlist(value.to_owned())));
        }
        let scene = if kind == "scene" {
            let sources = self.root["scenes"][value]
                .as_array()
                .with_context(|| format!("{at} refers to a missing scene"))?;
            ensure!(sources.len() <= 128, "{at} has more than 128 layers");
            self.spend(sources.len() * 64)?;
            let mut layers = Vec::new();
            for (i, source) in sources.iter().enumerate() {
                match self.layer(source, Some(number(&src["tempo"], 1.))) {
                    Ok(layer) => layers.push(layer),
                    Err(e) => self
                        .warnings
                        .push(format!("{at}, layer {} omitted ({e}).", i + 1)),
                }
            }
            self.used_scenes.insert(value.to_owned());
            if layers.is_empty() && !sources.is_empty() {
                self.warnings
                    .push(format!("{at} omitted because no layers could be imported."));
                return Ok(None);
            }
            Scene {
                name: value.to_owned(),
                layers,
            }
        } else {
            let layer = match self.layer(src, None) {
                Ok(layer) => layer,
                Err(e) => {
                    self.warnings.push(format!("{at} omitted ({e})."));
                    return Ok(None);
                }
            };
            let name = match layer.kind.as_str() {
                "media" => Path::new(value)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                "text" => value.chars().take(30).collect(),
                _ => value.strip_prefix("fx:").unwrap_or(value).to_owned(),
            };
            Scene {
                name,
                layers: vec![layer],
            }
        };
        Ok(Some(self.insert(scene)?))
    }

    fn playlist(&mut self, data: &Value, index: usize) -> Result<Playlist> {
        let items = data["items"]
            .as_array()
            .context("Expected Python playlist items")?;
        let mut list = Playlist {
            items: Vec::new(),
            looped: data["loop"] == true,
            limit_ms: duration(&data["duration"], true),
            ..Default::default()
        };
        if data["panel_slots"] == true {
            self.warnings.push(format!(
                "Playlist {index} uses stored panel slots. Only its cues were imported."
            ));
        }
        for (i, src) in items.iter().enumerate() {
            if let Some(target) = self.target(src, &format!("Playlist {index}, cue {}", i + 1))? {
                list.items.push(Cue {
                    target,
                    duration_ms: duration(&src["duration"], false),
                });
            }
        }
        Ok(list)
    }

    fn library(&mut self, project: &mut Project) -> Result<()> {
        if let Some(data) = self.root.get("pixel_library") {
            if let Some(sprites) = data.as_object() {
                let library = std::sync::Arc::make_mut(&mut project.pixel_library);
                for (name, value) in sprites {
                    if Project::valid_sprite_name(name)
                        && let Ok(sprite) = (self.pixels)(value)
                    {
                        self.spend(name.len() + sprite.len())?;
                        library.insert(name.clone(), sprite.into());
                    }
                }
                let skipped = sprites.len() - library.len();
                if skipped > 0 {
                    self.warnings.push(format!(
                        "Pixel library entries omitted (invalid or unsupported): {skipped}."
                    ));
                }
            } else {
                self.warnings.push("Invalid pixel library omitted.".into());
            }
        }
        let mut list = Playlist::default();
        let duration_ms = duration(&self.root["seconds"], false);
        if let Some(scenes) = self.root["scenes"].as_object() {
            for (i, name) in scenes.keys().enumerate() {
                if !self.used_scenes.contains(name)
                    && let Some(target) = self.target(
                        &json!({"kind": "scene", "value": name}),
                        &format!("Library scene {}", i + 1),
                    )?
                {
                    list.items.push(Cue {
                        target,
                        duration_ms,
                    });
                }
            }
        }
        if let Some(assets) = self.root["assets"].as_array() {
            for (i, path) in assets.iter().enumerate() {
                if !self.used_media.contains(&self.base.join(string(path)))
                    && let Some(target) = self.target(
                        &json!({"kind": "media", "value": path}),
                        &format!("Library item {}", i + 1),
                    )?
                {
                    list.items.push(Cue {
                        target,
                        duration_ms,
                    });
                }
            }
        }
        if !list.items.is_empty() {
            let mut name = "Imported library".to_owned();
            let mut n = 2;
            while project.playlists.contains_key(&name) {
                name = format!("Imported library {n}");
                n += 1;
            }
            self.warnings
                .push(format!("Unused scenes and images are in “{name}”."));
            project.playlists.insert(name, list);
        }
        Ok(())
    }

    fn convert(mut self) -> Result<Report> {
        let root = self.root;
        ensure!(
            root.get("version").is_none() || root.get("selected").is_none(),
            "Open Rust projects directly instead of importing them"
        );
        ensure!(
            root.get("playlists").is_none_or(Value::is_object)
                && root.get("scenes").is_none_or(Value::is_object)
                && root.get("panels").is_none_or(Value::is_array),
            "Invalid Python project structure"
        );
        let panels = match root["panels"].as_array() {
            Some(data) if !data.is_empty() => {
                ensure!(data.len() <= 4, "At most four panels are supported");
                data.iter()
                    .map(|p| panel(p, false))
                    .collect::<Result<_>>()?
            }
            _ => vec![panel(root, true)?],
        };
        let mut project = Project {
            panels,
            ..Default::default()
        };
        if let Some(lists) = root["playlists"].as_object().filter(|l| !l.is_empty()) {
            project.playlists.clear();
            for (i, (name, list)) in lists.iter().enumerate() {
                project
                    .playlists
                    .insert(name.clone(), self.playlist(list, i + 1)?);
            }
            project.selected = match root["selected_list"].as_str() {
                Some(name) if lists.contains_key(name) => name.to_owned(),
                _ => {
                    self.warnings.push(
                        "No valid selected playlist. Check the active list before playback.".into(),
                    );
                    lists.keys().next().unwrap().clone()
                }
            };
        } else {
            let items = root["playlist"]
                .as_array()
                .context("Expected a Python project with playlists")?;
            for (i, value) in items.iter().enumerate() {
                if let Some(target) = self.target(
                    &json!({"kind": "media", "value": value}),
                    &format!("Cue {}", i + 1),
                )? {
                    project.playlist_mut().items.push(Cue {
                        target,
                        duration_ms: duration(&root["seconds"], false),
                    });
                }
            }
        }
        self.library(&mut project)?;
        project.scenes = self.scenes;
        if let Some(program) = root.get("program") {
            project.schedule =
                crate::schedule::Schedule::import(program, &project.playlists, &mut self.warnings);
        }
        project
            .validate()
            .context("Check panel settings and playlist references")?;
        ensure!(
            serde_json::to_vec_pretty(&project)?.len() as u64 <= MAX_PROJECT_BYTES,
            "Imported project exceeds the size limit"
        );
        if self.text_used {
            self.warnings.push(
                "Tiny5 is preserved. Other fonts use Hack. Check line lengths and scroll timing."
                    .into(),
            );
        }
        if !self.used_media.is_empty() {
            self.warnings.push(
                "Images are linked. Keep the original media files in place and preview before playback."
                    .into(),
            );
        }
        if project
            .scenes
            .values()
            .flat_map(|scene| &scene.layers)
            .any(|l| l.kind == "audio-eq")
        {
            self.warnings.push(
                "EQ visuals imported. Select a device, adjust gain and start listening in Audio EQ.".into(),
            );
        }
        if root.get("rules").is_some() {
            self.warnings
                .push("Alert rules and account settings remain in the Python app.".into());
        }
        Ok(Report {
            project,
            warnings: self.warnings,
            football_stages: football_stages(root),
        })
    }
}

pub fn import(path: &Path) -> Result<Report> {
    import_with_pixels(path, |_| anyhow::bail!("pixel art decoder unavailable"))
}

pub fn import_with_pixels(path: &Path, pixels: fn(&Value) -> Result<String>) -> Result<Report> {
    let metadata = fs::metadata(path)?;
    ensure!(metadata.is_file(), "Expected a regular Python project file");
    ensure!(metadata.len() <= MAX_PROJECT_BYTES, "Project too large");
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_PROJECT_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_PROJECT_BYTES, "Project too large");
    let root: Value = serde_json::from_slice(&bytes).context("Invalid Python project JSON")?;
    let full = std::path::absolute(path)?;
    Importer {
        pixels,
        root: &root,
        base: full.parent().context("Missing project directory")?,
        used_media: BTreeSet::new(),
        used_scenes: BTreeSet::new(),
        scenes: BTreeMap::new(),
        warnings: Vec::new(),
        budget: MAX_PROJECT_BYTES as usize,
        text_used: false,
    }
    .convert()
}
