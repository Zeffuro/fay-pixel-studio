use super::{Deck, Project, find_scene};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageEncoder, Rgb, RgbImage, codecs::png::PngEncoder, imageops};
use pixel_core::{Canvas, PreparedScene, Registry, Scene};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{
    Arc,
    mpsc::{self, SyncSender},
};
use std::time::{Duration, Instant};

const MAX_KEYS: usize = 64;
const SOURCE_BUDGET: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, serde::Serialize)]
pub(super) struct Thumbnail {
    image: String,
    live: bool,
}

type Reply = SyncSender<Option<Thumbnail>>;
type Size = (u32, u32);
struct Job {
    scene: Scene,
    size: Size,
    reply: Reply,
}

pub(super) struct Worker(SyncSender<Job>);

impl Worker {
    fn start(registry: Arc<Registry>) -> Option<Self> {
        let (sender, jobs) = mpsc::sync_channel::<Job>(1);
        std::thread::Builder::new()
            .name("key-preview".into())
            .spawn(move || {
                let mut cache = Cache::default();
                loop {
                    let job = match jobs.recv_timeout(Duration::from_secs(15)) {
                        Ok(job) => job,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            cache.0.clear();
                            continue;
                        }
                    };
                    cache.0.retain(|entry| {
                        !entry.image.live || entry.updated.elapsed() < Duration::from_secs(15)
                    });
                    let _ = catch_unwind(AssertUnwindSafe(|| {
                        cache.respond(&registry, job, Instant::now())
                    }));
                }
            })
            .ok()?;
        Some(Self(sender))
    }
}

impl Deck {
    pub(super) fn preview(
        &mut self,
        doc: &Project,
        registry: &Arc<Registry>,
        item: &str,
        reply: Reply,
    ) {
        let (Some((id, _)), Ok(wall)) = (find_scene(doc, item), doc.wall()) else {
            let _ = reply.try_send(None);
            return;
        };
        let Ok(scene) = doc.resolved_scene(id) else {
            let _ = reply.try_send(None);
            return;
        };
        if self.thumbnails.is_none() {
            self.thumbnails = Worker::start(registry.clone());
        }
        if let Some(worker) = &self.thumbnails {
            let _ = worker.0.try_send(Job {
                scene: scene.into_owned(),
                size: wall.size(),
                reply,
            });
        }
    }
}

struct Entry {
    key: [u8; 32],
    image: Thumbnail,
    updated: Instant,
    prepared: Option<PreparedScene>,
    bytes: usize,
}

#[derive(Default)]
struct Cache(VecDeque<Entry>);

fn fingerprint(scene: &Scene, size: Size) -> Option<[u8; 32]> {
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(&(scene, size)).ok()?);
    for layer in &scene.layers {
        if let Some(child) = &layer.component {
            hash.update(fingerprint(child, layer.size.unwrap_or(size))?);
        }
        if layer.is_visible() && layer.kind == "media" {
            let meta = std::fs::metadata(layer.settings["path"].as_str()?).ok()?;
            hash.update(meta.len().to_le_bytes());
            let stamp = meta
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            hash.update(stamp.as_nanos().to_le_bytes());
        }
    }
    Some(hash.finalize().into())
}

impl Cache {
    fn respond(&mut self, registry: &Registry, job: Job, now: Instant) {
        let Some(key) = fingerprint(&job.scene, job.size) else {
            let _ = job.reply.try_send(None);
            return;
        };
        let stale = self
            .0
            .iter()
            .find(|e| e.key == key && e.image.live && e.prepared.is_none());
        let sent = stale.is_some_and(|e| job.reply.try_send(Some(e.image.clone())).is_ok());
        let image = self.render_key(registry, &job.scene, job.size, now, key);
        if !sent {
            let _ = job.reply.try_send(image);
        }
    }

    #[cfg(test)]
    fn render(
        &mut self,
        registry: &Registry,
        scene: &Scene,
        size: Size,
        now: Instant,
    ) -> Option<Thumbnail> {
        self.render_key(registry, scene, size, now, fingerprint(scene, size)?)
    }

    fn render_key(
        &mut self,
        registry: &Registry,
        scene: &Scene,
        size: Size,
        now: Instant,
        key: [u8; 32],
    ) -> Option<Thumbnail> {
        let mut prepared = None;
        if let Some(index) = self.0.iter().position(|e| e.key == key) {
            let entry = self.0.remove(index)?;
            if !entry.image.live || now.duration_since(entry.updated) < Duration::from_secs(2) {
                let result = entry.image.clone();
                self.0.push_back(entry);
                return Some(result);
            }
            prepared = entry.prepared;
        }
        let source = match prepared {
            Some(source) => source,
            None => scene.prepare(registry, size).ok()?,
        };
        let live = source.requires_live_input();
        let mut canvas = Canvas::default();
        source.render(0, &mut canvas);
        // Scrolling text and fade-ins can start on an empty frame.
        if source.animated() && canvas.rgb.iter().all(|&rgb| rgb == [0; 3]) {
            for at in [500, 1500, 3000] {
                source.render(at, &mut canvas);
                if canvas.rgb.iter().any(|&rgb| rgb != [0; 3]) {
                    break;
                }
            }
        }
        let image = Thumbnail {
            image: encode(size, canvas.rgb)?,
            live,
        };
        let bytes = source.retained_source_bytes();
        let prepared = (live && bytes <= SOURCE_BUDGET).then_some(source);
        let bytes = if prepared.is_some() { bytes } else { 0 };
        while self.0.len() >= MAX_KEYS
            || bytes + self.0.iter().map(|e| e.bytes).sum::<usize>() > SOURCE_BUDGET
        {
            self.0.pop_front();
        }
        self.0.push_back(Entry {
            key,
            image: image.clone(),
            updated: now,
            prepared,
            bytes,
        });
        Some(image)
    }
}

fn encode((w, h): Size, pixels: Vec<[u8; 3]>) -> Option<String> {
    let frame = RgbImage::from_raw(w, h, pixels.into_flattened())?;
    let scale = (136.0 / w as f32).min(100.0 / h as f32);
    let scaled = |n: u32| (n as f32 * scale).round().max(1.) as u32;
    let (width, height) = (scaled(w), scaled(h));
    let filter = if scale >= 1. {
        imageops::FilterType::Nearest
    } else {
        imageops::FilterType::Triangle
    };
    let frame = imageops::resize(&frame, width, height, filter);
    let mut key = RgbImage::from_pixel(144, 144, Rgb([10, 16, 24]));
    imageops::replace(
        &mut key,
        &frame,
        ((144 - width) / 2).into(),
        ((112 - height) / 2).into(),
    );
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(key.as_raw(), 144, 144, image::ExtendedColorType::Rgb8)
        .ok()?;
    Some(format!("data:image/png;base64,{}", STANDARD.encode(png)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_core::Layer;
    use serde_json::json;

    #[test]
    fn static_keys_cache_only_the_png_and_edits_change_the_result() -> anyhow::Result<()> {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry)?;
        let mut scene = Scene {
            name: "light".into(),
            layers: vec![Layer::new(
                "lamp",
                json!({"brightness": 100, "custom": true, "color": [255, 0, 0]}),
            )],
        };
        let mut cache = Cache::default();
        let now = Instant::now();
        let a = cache.render(&registry, &scene, (64, 16), now).unwrap();
        assert!(!a.live && cache.0[0].prepared.is_none());
        let next = now + Duration::from_secs(5);
        let b = cache.render(&registry, &scene, (64, 16), next).unwrap();
        assert_eq!(a.image, b.image);
        assert_eq!(cache.0[0].updated, now);
        let png = STANDARD.decode(a.image.strip_prefix("data:image/png;base64,").unwrap())?;
        let key = image::load_from_memory(&png)?.into_rgb8();
        assert_eq!(key.dimensions(), (144, 144));
        assert_eq!(key[(72, 56)].0, [255, 0, 0]);
        assert_eq!(key[(72, 113)].0, [10, 16, 24]);
        assert_ne!(
            a.image,
            cache
                .render(&registry, &scene, (32, 32), next)
                .unwrap()
                .image
        );
        scene.layers[0].settings["brightness"] = 20.into();
        assert_ne!(
            a.image,
            cache
                .render(&registry, &scene, (64, 16), next)
                .unwrap()
                .image
        );
        scene.layers = vec![Layer::new("clock", json!({}))];
        assert!(cache.render(&registry, &scene, (64, 16), now).unwrap().live);
        assert!(cache.0.back().unwrap().prepared.is_some());
        cache
            .render(&registry, &scene, (64, 16), now + Duration::from_secs(1))
            .unwrap();
        assert_eq!(cache.0.back().unwrap().updated, now);
        cache.render(&registry, &scene, (64, 16), next).unwrap();
        assert_eq!(cache.0.back().unwrap().updated, next);
        Ok(())
    }

    #[test]
    fn live_composites_over_the_memory_budget_reply_before_the_next_decode() -> anyhow::Result<()> {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry)?;
        let scene = Scene {
            name: "heavy".into(),
            layers: vec![Layer::new("clock", json!({}))],
        };
        let mut cache = Cache::default();
        let now = Instant::now();
        let size = (64, 16);
        cache.render(&registry, &scene, size, now).unwrap();
        let entry = cache.0.back_mut().unwrap();
        entry.prepared = None;
        entry.image.image = "previous".into();
        let (reply, result) = mpsc::sync_channel(1);
        cache.respond(
            &registry,
            Job { scene, size, reply },
            now + Duration::from_secs(5),
        );
        assert_eq!(result.try_recv()?.unwrap().image, "previous");
        assert!(
            cache
                .0
                .back()
                .unwrap()
                .image
                .image
                .starts_with("data:image/png")
        );
        Ok(())
    }
}
