use super::{Choice, Entry, Project, Target};
use crate::editor::templates::preview_registry;
use crate::profiles::{
    library::catalog::PACK_LIMIT,
    package::{self, Scope},
};
use anyhow::{Context, Result, ensure};
use pixel_core::{Canvas, Registry};
use pixel_timeline::Cue;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone)]
pub(super) struct Submission {
    pub entry: Entry,
    pub pack: Arc<Vec<u8>>,
    pub scenes: Vec<String>,
    pub playlists: Vec<String>,
    pub event: Option<String>,
    pub media: usize,
}

fn slug(name: &str, kind: &str, (w, h): (u32, u32)) -> String {
    let suffix = format!("-{w}x{h}");
    let mut id = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase();
    if id.is_empty() {
        id = kind.into();
    }
    id.truncate(64 - suffix.len());
    format!("{}{suffix}", id.trim_end_matches('-'))
}

fn frames(
    doc: &Project,
    registry: &Registry,
    target: &Target,
    pixels: usize,
) -> Result<Vec<Vec<u32>>> {
    let cue = Cue {
        target: target.clone(),
        duration_ms: 3000,
    };
    let batch = doc.compile_rows([doc.schedule.calendar.first().map_or(&cue, |e| &e.cue)]);
    ensure!(batch.errors.is_empty(), "{}", batch.errors.join(", "));
    ensure!(!batch.items.is_empty(), "Empty playlist");
    let mut canvas = Canvas::default();
    let mut frames = vec![];
    let count = (131_072 / pixels).min(6);
    let groups = batch.items.len().min(3).min(count);
    for group in 0..groups {
        let index = group * (batch.items.len() - 1) / (groups - 1).max(1);
        let clip = &batch.items[index];
        let Target::Scene(id) = &clip.target else {
            anyhow::bail!("Expected a compiled scene");
        };
        let scene = doc.prepare(registry, id)?;
        for i in 0..(count / groups + usize::from(group < count % groups)) {
            let ms = (500 + i as u64 * 250) % clip.duration_ms;
            scene.render(ms, &mut canvas);
            frames.push(
                canvas
                    .rgb
                    .iter()
                    .map(|&[r, g, b]| u32::from_be_bytes([0, r, g, b]))
                    .collect(),
            );
        }
    }
    if frames.iter().all(|f| f == &frames[0]) {
        frames.truncate(1);
    }
    Ok(frames)
}

impl Submission {
    pub fn prepare(mut doc: Project, choice: Choice) -> Result<Self> {
        let size = doc.wall()?.size();
        ensure!(
            size.0 <= 256 && size.1 <= 256,
            "Maximum catalog size is 256 × 256"
        );
        let (kind, scope, target) = match choice {
            Choice::Scene(id) => ("scene", Scope::Scene(id.clone()), Target::Scene(id)),
            Choice::Playlist(id) => (
                "playlist",
                Scope::Playlist(id.clone()),
                Target::Playlist(id),
            ),
            Choice::Event(event) => {
                ensure!(doc.schedule.calendar.contains(&event), "Missing event");
                let target = event.cue.target.clone();
                doc.schedule.calendar = vec![event];
                ("event", Scope::Event, target)
            }
        };
        doc.scene_library.folders.clear();
        doc.scene_library.assignments.clear();
        doc.scene_library.favorites.clear();
        let pack = package::encode(&doc, &scope)?;
        ensure!(
            pack.len() as u64 <= PACK_LIMIT,
            "Maximum pack size is 32 MiB"
        );
        drop(doc);
        let assets = tempfile::tempdir()?;
        let (doc, _) = package::decode(&pack, assets.path())?;
        let name = match &target {
            Target::Scene(id) => &doc.scenes.get(id).context("Missing scene")?.name,
            Target::Playlist(id) => id,
        };
        let registry = preview_registry()?;
        let frames = frames(&doc, &registry, &target, (size.0 * size.1) as usize)?;
        let layers = doc.scenes.values().flat_map(|s| &s.layers);
        let media = layers
            .clone()
            .filter(|l| l.kind == "media")
            .filter_map(|l| l.settings["path"].as_str())
            .filter(|s| !s.is_empty())
            .collect::<BTreeSet<_>>()
            .len();
        let mut tags = kind.to_owned();
        for source in layers.map(|l| l.kind.as_str()).collect::<BTreeSet<_>>() {
            if source != kind && registry.get(source).is_some() && tags.len() + source.len() < 256 {
                tags.push(' ');
                tags.push_str(source);
            }
        }
        let entry = Entry {
            id: slug(name, kind, size),
            name: name.clone(),
            tags,
            revision: 1,
            kind: kind.into(),
            size,
            sha256: format!("{:x}", Sha256::digest(&pack)),
            frames,
        };
        Ok(Self {
            entry,
            pack: Arc::new(pack),
            scenes: doc.scenes.values().map(|s| s.name.clone()).collect(),
            playlists: doc.playlists.keys().cloned().collect(),
            event: doc.schedule.calendar.first().map(|e| e.at.clone()),
            media,
        })
    }

    pub fn valid(&self) -> bool {
        let id = self.entry.id.as_str();
        self.entry.valid_metadata()
            && !self.entry.tags.contains(char::is_control)
            && !matches!(id, "con" | "aux" | "prn" | "nul")
            && !(id.len() == 4
                && (id.starts_with("com") || id.starts_with("lpt"))
                && id.as_bytes()[3].is_ascii_digit())
    }

    pub fn export(&self, parent: &Path) -> Result<PathBuf> {
        ensure!(self.valid(), "Invalid submission metadata");
        ensure!(
            parent.symlink_metadata()?.is_dir(),
            "Select a regular folder"
        );
        let entry = serde_json::to_vec(&self.entry)?;
        let dir = parent.join(format!("{}-v{}", self.entry.id, self.entry.revision));
        fs::create_dir(&dir).with_context(|| format!("Cannot create {}", dir.display()))?;
        let mut created = vec![];
        let mut write = |path, data: &[u8]| -> Result<()> {
            let mut file = File::create_new(&path)?;
            created.push(path);
            file.write_all(data)?;
            file.sync_all()?;
            Ok(())
        };
        if let Err(error) = write(dir.join(self.entry.file()), &self.pack)
            .and_then(|()| write(dir.join("entry.json"), &entry))
        {
            for path in created {
                let _ = fs::remove_file(path);
            }
            let _ = fs::remove_dir(&dir);
            return Err(error);
        }
        Ok(dir)
    }
}
