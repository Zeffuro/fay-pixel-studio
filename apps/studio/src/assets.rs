use crate::{Editor, video::Target};
use eframe::egui::{self, Ui};
use pixel_core::{Layer, Registry, Scene};
use pixel_show::Project;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{Arc, mpsc},
    time::Duration,
};

const PREVIEW_HEIGHT: f32 = 64.;
const SIZE: [usize; 2] = [80, 40];

#[derive(Default)]
pub(super) struct Browser {
    visible: bool,
    query: String,
    favorites: bool,
    media: Vec<Arc<Layer>>,
    rows: Option<Arc<[(String, Entry)]>>,
    thumbnails: BTreeMap<String, Preview>,
    library: std::sync::Weak<BTreeMap<String, Arc<str>>>,
    worker: Option<mpsc::SyncSender<Job>>,
}

enum Preview {
    Loading(mpsc::Receiver<Option<Animation>>),
    Ready(Animation),
    Missing,
}
struct Animation {
    frames: Vec<egui::TextureHandle>,
    duration: u64,
}
struct Job {
    layer: Layer,
    sender: mpsc::Sender<Option<Animation>>,
    ctx: egui::Context,
}

fn worker(registry: Arc<Registry>) -> mpsc::SyncSender<Job> {
    let (tx, rx) = mpsc::sync_channel::<Job>(1);
    std::thread::spawn(move || {
        for job in rx {
            let _ = job.sender.send(thumbnail(&registry, &job.layer, &job.ctx));
            job.ctx.request_repaint();
        }
    });
    tx
}

fn thumbnail(reg: &Registry, layer: &Layer, ctx: &egui::Context) -> Option<Animation> {
    let source = reg
        .prepare(
            &layer.kind,
            &layer.settings,
            (SIZE[0] as u32, SIZE[1] as u32),
        )
        .ok()?;
    let duration = source.duration_ms().unwrap_or(1000).max(1);
    let count = if source.animated() {
        (duration / 80).clamp(2, 24)
    } else {
        1
    };
    let mut pixels = vec![[0; 4]; SIZE[0] * SIZE[1]];
    let mut frames = Vec::new();
    for i in 0..count {
        pixels.fill([0; 4]);
        source.paint(duration * i / count, &mut pixels);
        let image = egui::ColorImage::from_rgba_unmultiplied(SIZE, pixels.as_flattened());
        frames.push(ctx.load_texture("asset", image, egui::TextureOptions::NEAREST));
    }
    Some(Animation { frames, duration })
}

enum Item {
    Media(Arc<Layer>),
    Drawing(Arc<str>),
}
struct Entry {
    label: String,
    item: Item,
}
impl Entry {
    fn layer(&self) -> Layer {
        match &self.item {
            Item::Media(l) => Layer {
                size: l.size,
                origin: l.origin,
                ..Layer::new("media", l.settings.clone())
            },
            Item::Drawing(clip) => Layer {
                name: self.label.clone(),
                ..Layer::new("pixel-art", json!({"repeat":true,"clip":clip.as_ref()}))
            },
        }
    }
}

fn media_layers(doc: &Project) -> impl Iterator<Item = &Layer> {
    doc.scenes
        .values()
        .flat_map(|s| &s.layers)
        .filter(|l| l.kind == "media")
}

fn collect(doc: &Project, media: &[Arc<Layer>]) -> BTreeMap<String, Entry> {
    let mut items = BTreeMap::new();
    for layer in media {
        if let Some(path) = layer.settings["path"].as_str().filter(|s| !s.is_empty()) {
            let label = Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(path)
                .to_owned();
            items.entry(format!("media:{path}")).or_insert(Entry {
                label,
                item: Item::Media(layer.clone()),
            });
        }
    }
    for (name, data) in doc.pixel_library.iter() {
        items.insert(
            format!("sprite:{name}"),
            Entry {
                label: name.clone(),
                item: Item::Drawing(data.clone()),
            },
        );
    }
    items
}

impl Browser {
    fn sync_library(&mut self, doc: &Project) {
        if !self.media.iter().map(Arc::as_ref).eq(media_layers(doc)) {
            self.media = media_layers(doc).cloned().map(Arc::new).collect();
            self.thumbnails.retain(|key, _| !key.starts_with("media:"));
            self.rows = None;
        }
        let current = Arc::downgrade(&doc.pixel_library);
        if !current.ptr_eq(&self.library) {
            self.thumbnails.retain(|key, _| !key.starts_with("sprite:"));
            self.library = current;
            self.rows = None;
        }
    }

    fn rows(&mut self, doc: &Project, fav: &BTreeSet<String>) -> Arc<[(String, Entry)]> {
        self.sync_library(doc);
        self.rows
            .get_or_insert_with(|| {
                let query = self.query.trim().to_lowercase();
                let mut rows: Vec<_> = collect(doc, &self.media)
                    .into_iter()
                    .filter(|(k, e)| {
                        (!self.favorites || fav.contains(k))
                            && (query.is_empty() || e.label.to_lowercase().contains(&query))
                    })
                    .collect();
                rows.sort_by_cached_key(|(k, e)| (!fav.contains(k), e.label.to_lowercase()));
                rows.into()
            })
            .clone()
    }

    pub(super) fn finish_frame(&mut self) {
        if !std::mem::take(&mut self.visible) {
            self.thumbnails.clear();
            self.worker = None;
            self.rows = None;
            self.media.clear();
        }
    }

    fn load(&mut self, ctx: &egui::Context, reg: &Arc<Registry>, visible: &[(String, Entry)]) {
        let keys: BTreeSet<_> = visible.iter().map(|(key, _)| key).collect();
        self.thumbnails.retain(|key, _| keys.contains(key));
        let pending = self
            .thumbnails
            .values()
            .filter(|v| matches!(v, Preview::Loading(_)))
            .count();
        let mut slots = 2usize.saturating_sub(pending);
        for (key, entry) in visible {
            if slots == 0 {
                break;
            }
            if self.thumbnails.contains_key(key) {
                continue;
            }
            let (sender, rx) = mpsc::channel();
            let tx = self.worker.get_or_insert_with(|| worker(reg.clone()));
            match tx.try_send(Job {
                layer: entry.layer(),
                ctx: ctx.clone(),
                sender,
            }) {
                Ok(()) => {
                    self.thumbnails.insert(key.clone(), Preview::Loading(rx));
                    slots -= 1;
                }
                Err(mpsc::TrySendError::Full(_)) => break,
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    self.worker = None;
                    self.thumbnails.insert(key.clone(), Preview::Missing);
                    break;
                }
            }
        }
    }

    fn preview(&mut self, ui: &mut Ui, key: &str) {
        let size = egui::vec2(ui.available_width().min(128.), PREVIEW_HEIGHT);
        if let Some(preview) = self.thumbnails.get_mut(key) {
            if let Preview::Loading(rx) = preview {
                match rx.try_recv() {
                    Ok(Some(a)) => *preview = Preview::Ready(a),
                    Err(mpsc::TryRecvError::Empty) => {}
                    _ => *preview = Preview::Missing,
                }
            }
            if let Preview::Ready(a) = preview {
                let t = ui.input(|i| (i.time * 1000.) as u64) % a.duration;
                let i = (t * a.frames.len() as u64 / a.duration) as usize;
                ui.image((a.frames[i].id(), size));
                if a.frames.len() > 1 {
                    ui.ctx().request_repaint_after(Duration::from_millis(80));
                }
                return;
            }
        }
        let missing = matches!(self.thumbnails.get(key), Some(Preview::Missing));
        ui.add_sized(size, egui::Label::new(if missing { "!" } else { "…" }));
        if !missing {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
    }
}

fn grid(
    ui: &mut Ui,
    count: usize,
    scroll: egui::ScrollArea,
    mut card: impl FnMut(&mut Ui, usize),
) -> std::ops::Range<usize> {
    let spacing = ui.spacing().item_spacing;
    let width = (ui.available_width() - ui.spacing().scroll.allocated_width()).max(1.);
    let columns = ((width + spacing.x) / (156. + spacing.x)).floor().max(1.) as usize;
    let card_width = ((width + spacing.x) / columns as f32 - spacing.x).min(188.);
    let control =
        ui.spacing().interact_size.y.max(
            ui.text_style_height(&egui::TextStyle::Button) + 2. * ui.spacing().button_padding.y,
        );
    let height = PREVIEW_HEIGHT + 3. * (control + spacing.y);
    scroll
        .show_rows(ui, height, count.div_ceil(columns), |ui, rows| {
            let visible = rows.start * columns..count.min(rows.end * columns);
            for row in rows {
                ui.horizontal_top(|ui| {
                    for i in row * columns..count.min((row + 1) * columns) {
                        ui.vertical(|ui| {
                            ui.set_width(card_width);
                            ui.set_height(height);
                            card(ui, i);
                        });
                    }
                });
            }
            visible
        })
        .inner
}

impl Editor {
    pub(super) fn asset_browser(&mut self, ui: &mut Ui) {
        let target = self
            .scene_id()
            .filter(|id| self.doc.scenes[*id].layers.len() < Scene::MAX_LAYERS)
            .map(str::to_owned);
        let mut insert = None;
        let mut import = false;
        let t = |key| self.lang.t(key);
        let browser = &mut self.assets;
        browser.visible = true;
        let fav = &mut self.settings.defaults.asset_favorites;
        let mut changed = false;
        let reset_scroll = ui
            .horizontal_wrapped(|ui| {
                let search_changed = ui
                    .add(
                        egui::TextEdit::singleline(&mut browser.query)
                            .hint_text(t("schedule-search"))
                            .desired_width(ui.available_width().min(170.)),
                    )
                    .changed();
                let favorites_changed = ui
                    .checkbox(&mut browser.favorites, t("assets-favorites"))
                    .changed();
                import = ui.button(t("import")).clicked();
                if ui.button(t("live-refresh")).clicked() {
                    browser.thumbnails.clear();
                }
                favorites_changed || search_changed
            })
            .inner;
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("asset-grid")
            .auto_shrink([false, false]);
        if reset_scroll {
            browser.rows = None;
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let rows = browser.rows(&self.doc, fav);
        if rows.is_empty() {
            ui.weak(t("assets-empty"));
        }
        let visible = grid(ui, rows.len(), scroll, |ui, i| {
            let (key, entry) = &rows[i];
            ui.push_id(key, |ui| {
                browser.preview(ui, key);
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(fav.contains(key), "★")
                        .on_hover_text(t("assets-favorites"))
                        .clicked()
                    {
                        if !fav.remove(key) {
                            fav.insert(key.clone());
                        }
                        changed = true;
                    }
                    ui.add(egui::Label::new(&entry.label).truncate())
                        .on_hover_text(key);
                });
                let valid = matches!(browser.thumbnails.get(key), Some(Preview::Ready(_)));
                if ui
                    .add_enabled(
                        valid && target.is_some(),
                        egui::Button::new(t("add-layer")).truncate(),
                    )
                    .clicked()
                {
                    insert = Some((target.clone(), entry.label.clone(), entry.layer()));
                }
                if ui
                    .add_enabled(valid, egui::Button::new(t("add-scene")).truncate())
                    .clicked()
                {
                    insert = Some((None, entry.label.clone(), entry.layer()));
                }
            });
        });
        browser.load(ui.ctx(), &self.registry, &rows[visible]);
        if changed {
            browser.rows = None;
            self.settings.mark_dirty();
        }
        if let Some((id, name, layer)) = insert {
            match id {
                Some(id) => self.insert_layer(&id, layer),
                None => {
                    let mut candidate = self.doc.clone();
                    let id = candidate.insert_scene(Scene {
                        name,
                        layers: vec![layer],
                    });
                    if candidate.fits_project_file() {
                        self.doc = candidate;
                        self.select_library(id);
                    } else {
                        self.message = t("art-project-limit");
                    }
                }
            }
        }
        if import && let Some(paths) = self.media_dialog().pick_files() {
            self.import_media(paths, Target::Library);
        }
    }
}

#[test]
fn grid_virtualizes_scroll_to_last_asset_and_reflows_in_a_narrow_dock() {
    let ctx = egui::Context::default();
    let render = |width: f32, count, offset| {
        let mut visible = 0..0;
        let mut cards = Vec::new();
        let _ = ctx.run_ui(Default::default(), |ui| {
            ui.set_width(width);
            cards.clear();
            let scroll = egui::ScrollArea::vertical()
                .max_height(240.)
                .vertical_scroll_offset(offset);
            visible = grid(ui, count, scroll, |_, i| cards.push(i));
        });
        assert_eq!(cards, visible.clone().collect::<Vec<_>>());
        visible
    };
    let top = render(640., 1_003, 0.);
    assert_eq!(top.start, 0);
    assert!(top.len() < 24);
    let middle = render(640., 1_003, 8_000.);
    assert!(middle.start > top.end && middle.end < 1_003);
    let end = render(640., 1_003, 80_000.);
    assert_eq!(end.end, 1_003);
    assert!(end.len() < 24);
    let narrow = render(140., 1_003, 0.);
    assert!(narrow.len() < top.len() && !narrow.is_empty());
    assert_eq!(render(140., 0, 0.), 0..0);
}

#[test]
fn scrolling_discards_stale_results_and_hiding_releases_the_worker() {
    let mut browser = Browser::default();
    let ctx = egui::Context::default();
    let reg = Arc::new(Registry::default());
    let mut doc = Project::default();
    for i in 0..12 {
        doc.save_sprite(&format!("Sprite {i}"), "invalid".into())
            .unwrap();
    }
    let rows = browser.rows(&doc, &BTreeSet::new());
    browser.visible = true;
    browser.load(&ctx, &reg, &rows[..6]);
    assert!((1..=2).contains(&browser.thumbnails.len()));
    browser.finish_frame();
    assert!(browser.worker.is_some());
    browser.load(&ctx, &reg, &rows[6..]);
    assert!(
        rows[..6]
            .iter()
            .all(|(key, _)| !browser.thumbnails.contains_key(key))
    );
    browser.finish_frame();
    assert!(browser.worker.is_none() && browser.thumbnails.is_empty());
}

#[test]
fn same_named_sprite_is_invalidated_on_edit_and_project_change() {
    let mut browser = Browser::default();
    let mut doc = Project::default();
    browser.sync_library(&doc);
    browser
        .thumbnails
        .insert("sprite:Flag".into(), Preview::Missing);
    browser.sync_library(&doc);
    assert_eq!(browser.thumbnails.len(), 1);
    Arc::make_mut(&mut doc.pixel_library).insert("Flag".into(), "data".into());
    browser.sync_library(&doc);
    assert!(browser.thumbnails.is_empty());
}

#[test]
fn repeated_media_is_one_entry_and_a_hidden_locked_layer_is_reusable() {
    let mut doc = Project::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../projects/north-pole/north-pole.json"),
    )
    .unwrap();
    let mut layer = Layer::new("media", json!({"path":"test.gif","repeat":true}));
    layer.visible = false;
    layer.locked = true;
    for s in doc.scenes.values_mut() {
        s.layers = vec![layer.clone()];
    }
    let mut browser = Browser::default();
    let entries = browser.rows(&doc, &BTreeSet::new());
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0, "media:test.gif");
    let copy = entries[0].1.layer();
    assert!(copy.visible && !copy.locked);
    assert_eq!(copy.settings, layer.settings);
    assert!(Arc::ptr_eq(&entries, &browser.rows(&doc, &BTreeSet::new())));
    doc.scenes.values_mut().next().unwrap().layers[0].settings["repeat"] = json!(false);
    let updated = browser.rows(&doc, &BTreeSet::new());
    assert_eq!(updated[0].1.layer().settings["repeat"], false);
}
