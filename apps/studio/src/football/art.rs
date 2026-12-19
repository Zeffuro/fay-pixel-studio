use base64::{Engine, engine::general_purpose::STANDARD};
use pixel_core::Scene;
use pixel_football::{
    archive::Match,
    live::{Fixture, Summary},
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{
        Condvar, LazyLock, Mutex,
        mpsc::{self, SyncSender},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Image {
    Badge(u64),
    Player(u64),
}

impl Image {
    fn path(self) -> String {
        match self {
            Self::Badge(n) => format!("teamlogos/soccer/500/{n}.png"),
            Self::Player(n) => format!("headshots/soccer/players/full/{n}.png"),
        }
    }

    fn local(self, dir: &Path) -> PathBuf {
        let name = match self {
            Self::Badge(n) => format!("team-{n}.rgba"),
            Self::Player(n) => format!("player-{n}.rgba"),
        };
        dir.join(name)
    }
}

fn cache_dir() -> Option<PathBuf> {
    Some(crate::startup::dirs().ok()?.cache_dir().join("football-v1"))
}

fn number(id: &str) -> Option<u64> {
    if !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    id.parse().ok().filter(|n| *n > 0)
}

#[derive(Default)]
struct Cache {
    entries: HashMap<Image, (Instant, Option<String>)>,
    pending: HashSet<Image>,
    generation: u64,
}

impl Cache {
    fn store(&mut self, key: Image, value: Option<String>) -> bool {
        if matches!(self.entries.get(&key), Some((_, Some(_)))) {
            return false;
        }
        if self.entries.len() >= 512
            && !self.entries.contains_key(&key)
            && let Some((&old, _)) = self.entries.iter().min_by_key(|(_, entry)| entry.0)
        {
            self.entries.remove(&old);
        }
        let changed = value.is_some();
        if changed {
            self.generation = self.generation.wrapping_add(1);
        }
        self.entries.insert(key, (Instant::now(), value));
        changed
    }
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);
static LOAD: LazyLock<SyncSender<Image>> = LazyLock::new(|| {
    let (tx, rx) = mpsc::sync_channel::<Image>(2 + 128 + 2 * 128);
    let rx = std::sync::Arc::new(Mutex::new(rx));
    for _ in 0..3 {
        let rx = rx.clone();
        let _ = std::thread::Builder::new()
            .name("football-art".into())
            .spawn(move || {
                loop {
                    let item = rx.lock().unwrap().recv();
                    let Ok(key) = item else { break };
                    let value = load(key);
                    let mut cache = CACHE.lock().unwrap();
                    cache.pending.remove(&key);
                    cache.store(key, value);
                }
            });
    }
    tx
});

static HTTP: LazyLock<pixel_http::Agent> =
    LazyLock::new(|| pixel_http::https(3, 6, pixel_http::Status::RejectErrors));

fn decode(bytes: &[u8]) -> Option<String> {
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1536);
    limits.max_image_height = Some(1536);
    limits.max_alloc = Some(24 * 1024 * 1024);
    reader.limits(limits);
    pixel_football::cards::encode(&reader.decode().ok()?.to_rgba8())
}

const PIXEL_BYTES: usize = 16 * 16 * 4;

fn read_cached(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() != PIXEL_BYTES as u64 {
        return None;
    }
    let mut bytes = [0; PIXEL_BYTES];
    file.read_exact(&mut bytes).ok()?;
    Some(STANDARD.encode(bytes))
}

fn load(key: Image) -> Option<String> {
    let file = cache_dir().map(|dir| key.local(&dir));
    if let Some(encoded) = file.as_deref().and_then(read_cached) {
        return Some(encoded);
    }
    let url = format!("https://a.espncdn.com/i/{}", key.path());
    let bytes = HTTP
        .get(&url)
        .call()
        .ok()?
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_to_vec()
        .ok()?;
    let encoded = decode(&bytes)?;
    if let Some(path) = file
        && let Some(parent) = path.parent()
        && let Ok(bytes) = STANDARD.decode(&encoded)
        && std::fs::create_dir_all(parent).is_ok()
        && let Ok(mut temp) = tempfile::NamedTempFile::new_in(parent)
        && std::io::Write::write_all(&mut temp, &bytes).is_ok()
    {
        let _ = temp.persist_noclobber(path);
    }
    Some(encoded)
}

fn request(key: Image) {
    if cfg!(test) {
        return;
    }
    let mut cache = CACHE.lock().unwrap();
    if let Some((at, value)) = cache.entries.get_mut(&key) {
        if value.is_some() {
            *at = Instant::now();
            return;
        }
        if at.elapsed() < Duration::from_secs(900) {
            return;
        }
    }
    if cache.pending.contains(&key) || LOAD.try_send(key).is_err() {
        return;
    }
    cache.pending.insert(key);
}

pub fn generation() -> u64 {
    CACHE.lock().unwrap().generation
}

pub(super) fn cached_pixels(id: &str, team: bool) -> Option<Vec<u8>> {
    let id = number(id)?;
    let key = if team {
        Image::Badge(id)
    } else {
        Image::Player(id)
    };
    let cache = CACHE.lock().unwrap();
    let encoded = cache.entries.get(&key)?.1.as_ref()?;
    if encoded.len() != PIXEL_BYTES.div_ceil(3) * 4 {
        return None;
    }
    let bytes = STANDARD.decode(encoded).ok()?;
    (bytes.len() == PIXEL_BYTES).then_some(bytes)
}

struct ArchiveJob {
    keys: HashSet<Image>,
    ctx: eframe::egui::Context,
}

impl ArchiveJob {
    fn read(self, dir: &Path) {
        let mut changed = false;
        for key in self.keys {
            if matches!(CACHE.lock().unwrap().entries.get(&key), Some((_, Some(_)))) {
                continue;
            }
            if let Some(data) = read_cached(&key.local(dir)) {
                changed |= CACHE.lock().unwrap().store(key, Some(data));
            }
        }
        if changed {
            self.ctx.request_repaint();
        }
    }
}

static NEXT: Mutex<[Option<ArchiveJob>; 2]> = Mutex::new([None, None]);
static WAKE: Condvar = Condvar::new();
static READER: LazyLock<()> = LazyLock::new(|| {
    let _ = std::thread::Builder::new()
        .name("archive-art".into())
        .spawn(|| {
            loop {
                let job = {
                    let mut next = WAKE
                        .wait_while(NEXT.lock().unwrap(), |jobs| {
                            jobs.iter().all(Option::is_none)
                        })
                        .unwrap();
                    next.iter_mut().find_map(Option::take).unwrap()
                };
                if let Some(dir) = cache_dir() {
                    job.read(&dir);
                }
            }
        });
});

pub(super) fn warm_archive(data: &Match, ctx: &eframe::egui::Context) {
    if cfg!(test) {
        return;
    }
    LazyLock::force(&READER);
    NEXT.lock().unwrap()[0] = Some(ArchiveJob {
        keys: images(&data.game, &data.players, &data.events, true),
        ctx: ctx.clone(),
    });
    WAKE.notify_one();
}

pub(super) fn warm_badges<'a>(ids: impl Iterator<Item = &'a str>, ctx: &eframe::egui::Context) {
    if cfg!(test) {
        return;
    }
    let keys = ids
        .filter_map(number)
        .map(Image::Badge)
        .collect::<HashSet<_>>();
    if !keys.is_empty() {
        LazyLock::force(&READER);
        NEXT.lock().unwrap()[1] = Some(ArchiveJob {
            keys,
            ctx: ctx.clone(),
        });
        WAKE.notify_one();
    }
}

pub fn teams(game: &Fixture) {
    for id in [&game.home_id, &game.away_id] {
        if let Some(id) = number(id) {
            request(Image::Badge(id))
        }
    }
}

fn images(
    game: &Fixture,
    players: &[pixel_football::archive::Player],
    events: &[pixel_football::archive::Event],
    archive: bool,
) -> HashSet<Image> {
    let mut keys = HashSet::new();
    for id in [&game.home_id, &game.away_id]
        .into_iter()
        .filter_map(|s| number(s))
    {
        keys.insert(Image::Badge(id));
    }
    for e in events.iter().rev().take(128) {
        for id in [&e.player_id, &e.second_id] {
            if let Some(id) = number(id) {
                keys.insert(Image::Player(id));
            }
        }
    }
    for id in players
        .iter()
        .filter(|p| archive || p.starter || !p.headshot.is_empty())
        .filter_map(|p| number(&p.id))
        .take(if archive { 128 } else { 64 })
    {
        keys.insert(Image::Player(id));
    }
    keys
}

pub fn live(data: &Summary) {
    for key in images(&data.game, &data.players, &data.events, false) {
        request(key);
    }
}

pub(super) struct Artwork(HashSet<Image>);

impl Artwork {
    pub fn fetch(data: &Match) -> Self {
        let keys = images(&data.game, &data.players, &data.events, true);
        for &key in &keys {
            request(key);
        }
        Self(keys)
    }
    pub fn status(&self) -> (usize, usize, bool) {
        let cache = CACHE.lock().unwrap();
        let ready = self
            .0
            .iter()
            .filter(|key| matches!(cache.entries.get(key), Some((_, Some(_)))))
            .count();
        (ready, self.0.len(), !self.0.is_disjoint(&cache.pending))
    }
}

pub fn decorate(scene: &mut Scene) {
    let cache = CACHE.lock().unwrap();
    for layer in &mut scene.layers {
        if !layer.kind.starts_with("football.") {
            continue;
        }
        let v = &mut layer.settings;
        let fill = |v: &mut Value, field: &str, key: Image| {
            if let Some((_, Some(data))) = cache.entries.get(&key) {
                v[field] = Value::String(data.clone());
            }
        };
        for (src, dst) in [
            ("home_id", "home_badge"),
            ("away_id", "away_badge"),
            ("club_id", "badge"),
        ] {
            if let Some(id) = v[src].as_str().and_then(number) {
                fill(v, dst, Image::Badge(id));
            }
        }
        if let Some(cards) = v.get_mut("cards").and_then(Value::as_array_mut) {
            for card in cards {
                if let Some(id) = card["player_id"].as_str().and_then(number) {
                    fill(card, "portrait", Image::Player(id));
                }
            }
        }
    }
}

#[cfg(test)]
pub(super) fn with_portrait<T>(id: u64, data: String, run: impl FnOnce() -> T) -> T {
    let key = Image::Player(id);
    let previous = CACHE
        .lock()
        .unwrap()
        .entries
        .insert(key, (Instant::now(), Some(data)));
    assert!(previous.is_none());
    let result = run();
    CACHE.lock().unwrap().entries.remove(&key);
    result
}

#[test]
fn remote_art_uses_only_numeric_ids_and_bounded_png() {
    for invalid in ["", "0", "7.png", "../2", "+2", "https://example.org"] {
        assert_eq!(number(invalid), None);
    }
    assert!(decode(b"bad png").is_none());
    assert_eq!(Image::Badge(142).path(), "teamlogos/soccer/500/142.png");
    let mut file = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(100, 50, image::Rgba([4, 8, 16, 255]))
        .write_to(&mut file, image::ImageFormat::Png)
        .unwrap();
    assert_eq!(
        STANDARD
            .decode(decode(file.get_ref()).unwrap())
            .unwrap()
            .len(),
        1024
    );
}

#[test]
fn archive_artwork_covers_the_entire_roster_even_without_recent_events() {
    let players = (1..=128)
        .map(|id| pixel_football::archive::Player {
            id: id.to_string(),
            ..Default::default()
        })
        .collect::<Vec<_>>();
    let keys = images(&Fixture::default(), &players, &[], true);
    assert_eq!(keys.len(), 128);
    assert!(keys.contains(&Image::Player(128)));
}

#[test]
fn offline_archive_loads_reserves_and_badges_without_caching_misses() {
    use pixel_football::archive::Player;
    let dir = tempfile::tempdir().unwrap();
    let mut data = Match::default();
    let id = 984773110;
    data.game.home_id = id.to_string();
    data.game.away_id = (id + 1).to_string();
    data.players.push(Player {
        id: id.to_string(),
        ..Default::default()
    });
    let artwork = Artwork::fetch(&data);
    assert_eq!(artwork.status(), (0, 3, false));
    let badge = Image::Badge(id);
    let portrait = Image::Player(id);
    let missing = Image::Badge(id + 1);
    std::fs::write(badge.local(dir.path()), [2; PIXEL_BYTES]).unwrap();
    std::fs::write(portrait.local(dir.path()), [3; PIXEL_BYTES]).unwrap();
    let run = || {
        ArchiveJob {
            keys: artwork.0.clone(),
            ctx: Default::default(),
        }
        .read(dir.path())
    };
    run();
    assert_eq!(artwork.status(), (2, 3, false));
    assert_eq!(
        cached_pixels(&id.to_string(), true).unwrap(),
        vec![2; PIXEL_BYTES]
    );
    assert_eq!(
        cached_pixels(&id.to_string(), false).unwrap(),
        vec![3; PIXEL_BYTES]
    );
    for len in [PIXEL_BYTES - 1, PIXEL_BYTES + 1] {
        std::fs::write(missing.local(dir.path()), vec![1; len]).unwrap();
        run();
        assert!(!CACHE.lock().unwrap().entries.contains_key(&missing));
    }
    let mut cache = CACHE.lock().unwrap();
    cache.entries.remove(&badge);
    cache.entries.remove(&portrait);
}

#[test]
fn malformed_memory_entries_are_rejected() {
    for len in [PIXEL_BYTES - 1, PIXEL_BYTES + 1, 8192] {
        with_portrait(984773112, STANDARD.encode(vec![0; len]), || {
            assert!(cached_pixels("984773112", false).is_none());
        });
    }
}

#[test]
fn disk_hits_survive_concurrent_download_failure_and_cache_eviction_is_bounded() {
    let mut cache = Cache::default();
    for id in 1..=512 {
        cache.store(Image::Player(id), None);
    }
    let key = Image::Badge(1);
    assert!(cache.store(key, Some(STANDARD.encode([0; PIXEL_BYTES]))));
    assert!(!cache.store(key, None));
    assert!(cache.entries[&key].1.is_some());
    assert_eq!(cache.entries.len(), 512);
    assert_eq!(cache.generation, 1);
}
