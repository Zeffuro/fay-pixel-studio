use anyhow::{Context, Result, bail, ensure};
use flate2::{Compression, bufread::GzDecoder, write::GzEncoder};
use pixel_core::Scene;
use pixel_outputs::Panel;
use pixel_show::{Project, atomic_write};
use pixel_timeline::Target;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{Read, Write},
    path::Path,
};

mod assets;
#[cfg(test)]
mod tests;

use assets::{Asset, Kind};

// One gzip member: signature/version, length-prefixed JSON, then length-prefixed
// blobs in first-reference order. Layer paths contain only decimal blob indices.
const SIGNATURE: &[u8] = b"FAYPACK\x01";
const MAX_MANIFEST: usize = 8 * 1024 * 1024;
const MAX_ASSETS: usize = 512;
const MAX_TOTAL: usize = 128 * 1024 * 1024;
pub(super) const MAX_FILE: u64 = 144 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Scope {
    Backup,
    All,
    Scene(String),
    Playlist(String),
    Event,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    scope: Scope,
    project: Project,
}

fn retain_scenes(doc: &mut Project, mut pending: Vec<String>) -> Result<()> {
    let mut keep = HashSet::new();
    while let Some(id) = pending.pop() {
        let scene = doc.scenes.get(&id).context("Missing scene")?;
        if keep.insert(id) {
            pending.extend(
                scene
                    .layers
                    .iter()
                    .filter_map(|l| l.component_id().map(str::to_owned)),
            );
        }
    }
    doc.scenes.retain(|key, _| keep.contains(key));
    let library = &mut doc.scene_library;
    library.favorites.retain(|id| keep.contains(id));
    library.templates.retain(|id| keep.contains(id));
    library.assignments.retain(|id, _| keep.contains(id));
    let used: HashSet<_> = library.assignments.values().collect();
    library.folders.retain(|name| used.contains(name));
    Ok(())
}

fn select(doc: &mut Project, scope: &Scope) -> Result<()> {
    match scope {
        Scope::Backup => return Ok(()),
        Scope::Event => {
            ensure!(
                doc.schedule.calendar.len() == 1,
                "Expected a single calendar event"
            );
            let mut event = doc.schedule.calendar.remove(0);
            ensure!(
                crate::schedule::calendar::parse(&event.at).is_some(),
                "Invalid event time"
            );
            let content = match &event.cue.target {
                Target::Scene(id) => Scope::Scene(id.clone()),
                Target::Playlist(id) => Scope::Playlist(id.clone()),
            };
            select(doc, &content)?;
            event.enabled = false;
            doc.schedule.calendar.push(event);
            return Ok(());
        }
        Scope::All => {}
        Scope::Scene(id) => {
            ensure!(doc.scenes.contains_key(id), "Missing scene");
            retain_scenes(doc, vec![id.clone()])?;
            let default = Project::default();
            doc.playlists = default.playlists;
            doc.selected = default.selected;
        }
        Scope::Playlist(id) => {
            let mut lists = HashSet::new();
            let mut scenes = HashSet::new();
            let mut pending = vec![id.clone()];
            while let Some(key) = pending.pop() {
                let list = doc.playlists.get(&key).context("Missing playlist")?;
                if !lists.insert(key) {
                    continue;
                }
                for cue in &list.items {
                    match &cue.target {
                        Target::Scene(key) => {
                            scenes.insert(key.clone());
                        }
                        Target::Playlist(key) => pending.push(key.clone()),
                    }
                }
            }
            doc.playlists.retain(|key, _| lists.contains(key));
            retain_scenes(doc, scenes.into_iter().collect())?;
            doc.selected.clone_from(id);
        }
    }
    doc.schedule = Default::default();
    doc.pixel_library = Default::default();
    for panel in &mut doc.panels {
        *panel = Panel {
            rotation: panel.rotation,
            ..Panel::new(
                format!("virtual-{}", panel.slot),
                panel.slot,
                panel.width,
                panel.height,
            )
        };
    }
    for layer in doc.scenes.values_mut().flat_map(|scene| &mut scene.layers) {
        if layer.kind == "text" {
            if layer.settings["input"] == "file" {
                layer.settings["input"] = "literal".into();
            }
            if let Some(fields) = layer.settings.as_object_mut() {
                fields.remove("path");
            }
        }
    }
    Ok(())
}

fn validate(doc: &mut Project) -> Result<()> {
    ensure!(doc.playlists.len() <= 512, "Too many playlists");
    doc.validate()?;
    if !doc.scene_order.is_empty() {
        doc.scene_order = doc.scene_ids().into_iter().map(str::to_owned).collect();
    }
    for scene in doc.scenes.values() {
        ensure!(scene.layers.len() <= Scene::MAX_LAYERS, "Too many layers");
        for layer in &scene.layers {
            validate_settings(&layer.settings, 0)?;
            if let Some(size) = layer.size {
                pixel_core::validate_size(size)?;
            }
            ensure!(
                layer.angle.is_finite()
                    && layer.opacity <= 100
                    && (1..=1000).contains(&layer.tempo),
                "Invalid layer transform"
            );
        }
    }
    Ok(())
}

fn validate_settings(value: &Value, depth: usize) -> Result<()> {
    ensure!(depth <= 24, "Layer settings too deeply nested");
    match value {
        Value::Array(values) => {
            for value in values {
                validate_settings(value, depth + 1)?;
            }
        }
        Value::Object(fields) => {
            for (key, value) in fields {
                ensure!(
                    !(key == "path" && depth > 0
                        || key.ends_with("_path")
                        || matches!(key.as_str(), "file" | "filename")),
                    "Unexpected file reference"
                );
                validate_settings(value, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn map_links(doc: &mut Project, mut map: impl FnMut(Kind, &str) -> Result<String>) -> Result<()> {
    for layer in doc.scenes.values_mut().flat_map(|scene| &mut scene.layers) {
        let path = &layer.settings["path"];
        let file = layer.kind == "text" && layer.settings["input"] == "file";
        if path.is_null() || path == "" {
            ensure!(!file, "Missing text file");
            continue;
        }
        let kind = match layer.kind.as_str() {
            "media" => Kind::Image,
            "text" if file => Kind::Text,
            "text" => {
                layer.settings["path"] = "".into();
                continue;
            }
            _ => bail!("Unexpected file reference"),
        };
        layer.settings["path"] =
            map(kind, path.as_str().context("Invalid file reference")?)?.into();
    }
    Ok(())
}

pub(super) fn export(doc: &Project, scope: &Scope, path: &Path) -> Result<()> {
    atomic_write(path, &encode(doc, scope)?)
}

pub(super) fn encode(doc: &Project, scope: &Scope) -> Result<Vec<u8>> {
    let mut project = doc.clone();
    select(&mut project, scope)?;
    validate(&mut project)?;
    let mut indices = HashMap::new();
    let mut assets = Vec::new();
    let mut remaining = MAX_TOTAL;
    map_links(&mut project, |kind, source| {
        let key = (kind, source.to_owned());
        if let Some(index) = indices.get(&key) {
            return Ok(format!("{index}"));
        }
        ensure!(assets.len() < MAX_ASSETS, "Too many files");
        let asset = Asset::read(kind, source, remaining)
            .with_context(|| format!("Cannot package {source}"))?;
        remaining -= asset.data.len();
        let index = assets.len();
        assets.push(asset);
        indices.insert(key, index);
        Ok(index.to_string())
    })?;
    check_restored_size(&project)?;
    let manifest = Manifest {
        scope: scope.clone(),
        project,
    };
    pack(&manifest, &assets)
}

fn check_restored_size(doc: &Project) -> Result<()> {
    // Reserve room for each generated relative media path, independent of the user's home directory.
    let mut budget = MAX_MANIFEST;
    for layer in doc.scenes.values().flat_map(|s| &s.layers) {
        if layer.settings["path"]
            .as_str()
            .is_some_and(|p| !p.is_empty())
        {
            budget = budget.saturating_sub(48);
        }
    }
    serde_json::to_writer_pretty(&mut vec![0; budget][..], doc)
        .context("Restored project too large")
}

fn pack(manifest: &Manifest, assets: &[Asset]) -> Result<Vec<u8>> {
    let json = serde_json::to_vec(manifest)?;
    ensure!(json.len() <= MAX_MANIFEST, "Manifest too large");
    let mut stream = GzEncoder::new(Vec::new(), Compression::fast());
    stream.write_all(SIGNATURE)?;
    for bytes in std::iter::once(&json).chain(assets.iter().map(|asset| &asset.data)) {
        stream.write_all(&u32::try_from(bytes.len())?.to_le_bytes())?;
        stream.write_all(bytes)?;
    }
    let bytes = stream.finish()?;
    ensure!(bytes.len() as u64 <= MAX_FILE, "Package too large");
    Ok(bytes)
}

fn read_record(reader: &mut impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut len = [0; 4];
    reader.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    ensure!(len <= limit, "Package record too large");
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub(super) fn import(path: &Path, parent: &Path) -> Result<(Project, Scope)> {
    let info = path.metadata()?;
    ensure!(
        info.is_file() && info.len() <= MAX_FILE,
        "Invalid package size"
    );
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)?;
    decode(&bytes, parent)
}

pub(super) fn decode(bytes: &[u8], parent: &Path) -> Result<(Project, Scope)> {
    ensure!(bytes.len() as u64 <= MAX_FILE, "Package too large");
    let mut reader = GzDecoder::new(bytes);
    let mut signature = [0; SIGNATURE.len()];
    reader.read_exact(&mut signature)?;
    ensure!(signature == SIGNATURE, "Unknown package version");
    let Manifest { scope, mut project } =
        serde_json::from_slice(&read_record(&mut reader, MAX_MANIFEST)?)?;
    select(&mut project, &scope)?;
    crate::schedule::disarm(&mut project);
    validate(&mut project)?;
    check_restored_size(&project)?;
    let dir = assets::destination(parent)?;
    let mut assets: Vec<Asset> = Vec::new();
    let mut remaining = MAX_TOTAL;
    map_links(&mut project, |kind, key| {
        let index = key.parse::<usize>().context("Expected an asset number")?;
        ensure!(
            index.to_string() == key && index < MAX_ASSETS,
            "Invalid asset number"
        );
        if index == assets.len() {
            let bytes = read_record(&mut reader, remaining.min(kind.limit()))?;
            remaining -= bytes.len();
            assets.push(Asset::new(kind, bytes)?);
        }
        let asset = assets.get(index).context("Missing packaged asset")?;
        ensure!(asset.kind == kind, "Conflicting asset type");
        let path = dir.join(asset.name(index));
        Ok(path
            .to_str()
            .context("Invalid destination path")?
            .to_owned())
    })?;
    ensure!(
        reader.read(&mut [0])? == 0 && reader.into_inner().is_empty(),
        "Trailing package data"
    );
    assets::write(&dir, &assets)?;
    Ok((project, scope))
}
