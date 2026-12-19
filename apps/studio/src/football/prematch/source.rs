use super::{Notice, Row, art, cards, next};
use chrono::Utc;
use pixel_core::{Descriptor, Layer, Registry, Scene, Source};
use pixel_show::playback::Interrupt;
use serde_json::json;
use std::sync::{Arc, Mutex};

pub(crate) const ID: &str = "football.fixture";

#[derive(Default)]
struct Data {
    rows: Vec<Row>,
    style: Notice,
}

#[derive(Clone, Default)]
pub(in crate::football) struct Upcoming(Arc<Mutex<Arc<Data>>>);

impl Upcoming {
    pub(in crate::football) fn publish(&self, rows: &[Row], style: &Notice) {
        let data = Data {
            rows: rows.to_vec(),
            style: style.clone(),
        };
        *self.0.lock().unwrap() = Arc::new(data);
    }

    pub(in crate::football) fn register(&self, registry: &mut Registry) -> anyhow::Result<()> {
        let feed = self.clone();
        let desc = Descriptor {
            id: ID,
            title: "fixture-title",
            defaults: json!({}),
            fields: vec![],
            prepare: |_, _| anyhow::bail!("Next match needs the live fixture list"),
        };
        registry.bind_live(desc, move |settings, size| {
            pixel_core::validate_size(size)?;
            let custom = settings
                .get("notice")
                .map(|v| serde_json::from_value(v.clone()))
                .transpose()?;
            Ok(Box::new(Banner {
                feed: feed.clone(),
                custom,
                size,
                timed: None,
                cache: Mutex::default(),
            }))
        })
    }

    pub(in crate::football) fn cue(name: String, duration_ms: u64) -> Interrupt {
        let scene = Scene {
            name,
            layers: vec![Layer::new(ID, json!({}))],
        };
        Interrupt {
            scene,
            duration_ms,
            slot: None,
        }
    }
}

struct Banner {
    feed: Upcoming,
    custom: Option<Notice>,
    size: (u32, u32),
    timed: Option<(Arc<Data>, i64)>,
    cache: Mutex<Option<Cached>>,
}

struct Cached {
    data: Arc<Data>,
    valid_until: i64,
    generation: u64,
    source: Box<dyn Source>,
}

impl Banner {
    fn paint_at(&self, unix: i64, ms: u64, pixels: &mut [[u8; 4]]) {
        let (data, unix) = self
            .timed
            .clone()
            .unwrap_or_else(|| (self.feed.0.lock().unwrap().clone(), unix));
        let mut cache = self.cache.lock().unwrap();
        let generation = art::generation();
        if cache.as_ref().is_none_or(|c| {
            !Arc::ptr_eq(&data, &c.data) || unix >= c.valid_until || c.generation != generation
        }) {
            let game = next(&data.rows, unix);
            let valid_until = game.map_or(i64::MAX, |g| g.kickoff_unix);
            let (scene, _) = self
                .custom
                .as_ref()
                .unwrap_or(&data.style)
                .banner(game, self.size, "TBD");
            let v = &scene.layers[0].settings;
            *cache = cards::prepare(v, self.size).ok().map(|source| Cached {
                data,
                valid_until,
                generation,
                source,
            });
        }
        if let Some(c) = cache.as_ref() {
            let time = if self.timed.is_some() {
                ms
            } else {
                ms % c.source.duration_ms().unwrap_or(1500)
            };
            c.source.paint(time, pixels);
        }
    }
}

impl Source for Banner {
    fn begin_cue(&mut self) -> Option<u64> {
        self.timed = Some((self.feed.0.lock().unwrap().clone(), Utc::now().timestamp()));
        self.duration_ms()
    }
    fn requires_live_input(&self) -> bool {
        true
    }
    fn duration_ms(&self) -> Option<u64> {
        let (data, unix) = self
            .timed
            .clone()
            .unwrap_or_else(|| (self.feed.0.lock().unwrap().clone(), Utc::now().timestamp()));
        let game = next(&data.rows, unix);
        Some(
            self.custom
                .as_ref()
                .unwrap_or(&data.style)
                .banner(game, self.size, "TBD")
                .1
                + 200,
        )
    }
    fn retained_bytes(&self) -> usize {
        self.cache
            .lock()
            .unwrap()
            .as_ref()
            .map_or(0, |c| c.source.retained_bytes())
    }
    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        self.paint_at(Utc::now().timestamp(), ms, pixels);
    }
}
