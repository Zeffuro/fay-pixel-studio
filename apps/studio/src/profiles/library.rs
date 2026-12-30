use super::{Editor, Ui, egui, package, transfer};
use anyhow::{Context, Result};
use catalog::{Download, Entry, KINDS};
use celebration::{Celebration, MIDNIGHT};
use chrono::{Datelike, Local};
use pixel_core::{Canvas, PreparedScene, Registry};
use std::{
    collections::BTreeMap,
    thread::JoinHandle,
    time::{Duration, Instant},
};

mod catalog;
mod celebration;
mod publish;
mod rehearsal;
#[cfg(test)]
mod tests;

const BUILTINS: [(&str, &str, &str); 9] = [
    ("nye", "event", "gallery-year"),
    ("countdown", "widget", "gallery-now"),
    ("finale", "playlist", "gallery-fire"),
    ("fireworks", "scene", "sources-particles-fireworks"),
    ("confetti", "scene", "sources-particles-confetti"),
    ("stars", "scene", "sources-particles-stars"),
    ("sparks", "scene", "sources-particles-sparks"),
    ("snow", "scene", "sources-panel-snow"),
    ("gold", "style", "Midnight Gold"),
];

#[derive(Default)]
pub(super) struct Library {
    remote: Vec<Entry>,
    task: Option<JoinHandle<Result<Download>>>,
    status: String,
    filter: String,
    category: String,
    all_sizes: bool,
    choice: usize,
    custom: Option<Celebration>,
    preview: Option<Preview>,
    style: Option<(String, Vec<u8>)>,
    versions: Option<BTreeMap<String, u32>>,
    style_revision: Option<(String, u32)>,
    publisher: Option<publish::Wizard>,
}

struct Preview {
    size: (u32, u32),
    scenes: Vec<(u64, usize)>,
    prepared: Vec<PreparedScene>,
    started: Instant,
    offset: u64,
    testing: Option<std::sync::Weak<pixel_show::playback::CalendarStatus>>,
    duration: u64,
    canvas: Canvas,
}

impl Preview {
    fn new(reg: &Registry, settings: &Celebration, id: &str, size: (u32, u32)) -> Result<Self> {
        let mut scenes = vec![];
        let (doc, scope) = settings.pack(id, size, Local::now().year() + 1);
        let mut duration = 0;
        let epoch = celebration::preview_epoch();
        let mut prepared = Vec::new();
        let mut seen = BTreeMap::new();
        let mut add = |id: &str, ms: u64| -> Result<()> {
            let source = &doc.scenes[id];
            let index = if let Some(&known) = seen.get(id) {
                known
            } else {
                let index = prepared.len();
                if source.layers.iter().any(|l| l.kind == "countdown") {
                    let before = if scope == package::Scope::Event {
                        MIDNIGHT as i64 - duration as i64
                    } else {
                        15_000
                    };
                    let mut scene = source.clone();
                    rehearsal::set_clock(&mut scene, epoch, before);
                    prepared.push(scene.prepare(reg, size)?);
                } else {
                    seen.insert(id.to_owned(), index);
                    prepared.push(source.prepare(reg, size)?);
                }
                index
            };
            scenes.push((duration, index));
            duration += ms;
            Ok(())
        };
        match &scope {
            package::Scope::Scene(key) => {
                add(key, if id == "countdown" { 20_000 } else { 60_000 })?
            }
            package::Scope::Playlist(key) => {
                for clip in pixel_timeline::compile(&doc.playlists, key)?.items() {
                    add(&clip.scene_id, clip.duration_ms)?;
                }
            }
            _ => {
                for clip in doc.sequence()?.items() {
                    add(&clip.scene_id, clip.duration_ms)?;
                }
            }
        }
        let mut p = Self {
            size,
            scenes,
            prepared,
            started: Instant::now(),
            offset: 0,
            testing: None,
            duration,
            canvas: Default::default(),
        };
        if id == "nye" {
            p.seek(MIDNIGHT - 15_000);
        }
        Ok(p)
    }

    fn seek(&mut self, ms: u64) {
        self.testing = None;
        self.offset = ms;
        self.started = Instant::now();
    }

    fn frame(&mut self, at: u64) -> &[[u8; 3]] {
        let (start, scene) = self.scenes.iter().rev().find(|(t, _)| *t <= at).unwrap();
        self.prepared[*scene].render(at - start, &mut self.canvas);
        &self.canvas.rgb
    }
}

fn display(
    ui: &mut Ui,
    leds: &mut crate::preview::led::Leds,
    (w, h): (u32, u32),
    pixels: &[[u8; 3]],
) {
    let scale = (ui.available_width() / w as f32)
        .min(208. / h as f32)
        .min(18.);
    let (area, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), h as f32 * scale + 16.),
        egui::Sense::hover(),
    );
    let rect = egui::Rect::from_center_size(
        area.center(),
        egui::vec2(w as f32 * scale, h as f32 * scale),
    );
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 4., crate::INK);
    leds.draw(&painter, rect, w as usize, pixels);
    ui.ctx().request_repaint_after(Duration::from_millis(50));
}

impl Library {
    fn start(&mut self, f: impl FnOnce() -> Result<Download> + Send + 'static) {
        self.status.clear();
        match std::thread::Builder::new().name("Library".into()).spawn(f) {
            Ok(task) => self.task = Some(task),
            Err(err) => self.status = err.to_string(),
        }
    }

    fn open(
        &mut self,
        editor: &mut Editor,
        name: String,
        kind: &str,
        size: (u32, u32),
        bytes: Vec<u8>,
    ) -> Result<()> {
        if kind == "style" {
            crate::settings::review_style(&bytes)?;
            self.style_revision = None;
            self.style = Some((name, bytes));
        } else {
            let p = &mut editor.profiles;
            anyhow::ensure!(!p.editing() && p.owns_lock(), "Profiles unavailable");
            p.transfer = Some(transfer::Dialog::from_library(
                name,
                p.managed,
                p.root.as_deref().context("Profiles unavailable")?,
                &bytes,
                size,
                kind,
            )?);
        }
        Ok(())
    }

    pub(super) fn record(&mut self, root: Option<&std::path::Path>, (id, revision): (String, u32)) {
        if let (Some(root), Some(versions)) = (root, &mut self.versions) {
            versions.insert(id, revision);
            if let Err(err) = pixel_show::atomic_write(
                &root.join("library-versions.json"),
                &serde_json::to_vec(versions).unwrap(),
            ) {
                self.status = err.to_string();
            }
        }
    }

    fn poll(&mut self, editor: &mut Editor, ui: &Ui) -> Result<()> {
        let path = editor
            .profiles
            .root
            .as_ref()
            .map(|r| r.join("library-versions.json"));
        if self.versions.is_none() {
            self.versions = Some(
                path.as_ref()
                    .and_then(|p| std::fs::read(p).ok())
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .unwrap_or_default(),
            );
        }
        if self.task.as_ref().is_some_and(|t| t.is_finished()) && !editor.profiles.editing() {
            match self
                .task
                .take()
                .unwrap()
                .join()
                .map_err(|_| anyhow::anyhow!("Library worker stopped"))??
            {
                Download::Catalog(entries) => {
                    let size = editor.doc.wall()?.size();
                    self.choice = entries
                        .iter()
                        .position(|entry| self.all_sizes || entry.fits(size))
                        .map_or(0, |i| BUILTINS.len() + i);
                    self.style = None;
                    self.preview = None;
                    self.remote = entries;
                    self.status =
                        format!("{} · {}", editor.lang.t("gallery-web"), self.remote.len());
                }
                Download::Review(dialog) => editor.profiles.transfer = Some(*dialog),
                Download::Style(e, bytes) => {
                    self.style_revision = Some((e.id, e.revision));
                    self.style = Some((e.name, bytes));
                }
            }
        }
        if self.task.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        }
        Ok(())
    }

    fn show(&mut self, ui: &mut Ui, editor: &mut Editor) -> Result<()> {
        if let Some(wizard) = &mut self.publisher {
            if wizard.show(ui, editor, &self.remote) {
                self.publisher = None;
            }
            return Ok(());
        }
        let t = |k| editor.lang.t(k);
        let wall = editor.doc.wall()?.size();
        let size = if wall.0 <= 256 && wall.1 <= 256 {
            wall
        } else {
            (64, 16)
        };
        let before = self.choice;
        ui.horizontal_wrapped(|ui| {
            ui.heading(t("gallery-title"));
            if ui
                .add_enabled(self.task.is_none(), egui::Button::new(t("gallery-browse")))
                .clicked()
            {
                self.start(catalog::refresh);
            }
            if self.task.is_some() {
                ui.spinner();
            } else if ui.button(t("publish-open")).clicked() {
                self.publisher = Some(publish::Wizard::new(editor));
            }
        });
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .desired_width(156.)
                    .hint_text(t("schedule-search")),
            );
            let title = |id: &str| {
                KINDS
                    .iter()
                    .find(|(k, _)| *k == id)
                    .map_or_else(|| t("gallery-type"), |(_, key)| t(key))
            };
            egui::ComboBox::from_id_salt("library-kind")
                .selected_text(title(&self.category))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.category, String::new(), t("gallery-type"));
                    for (id, key) in KINDS {
                        ui.selectable_value(&mut self.category, id.into(), t(key));
                    }
                });
            let mut matching = !self.all_sizes;
            ui.checkbox(
                &mut matching,
                format!("{} · {} × {}", t("gallery-fit"), wall.0, wall.1),
            );
            self.all_sizes = !matching;
        });
        ui.separator();
        let mut items = vec![];
        for i in 0..BUILTINS.len() + self.remote.len() {
            let (name, kind, dims, tags) = if let Some(&(id, kind, key)) = BUILTINS.get(i) {
                (
                    if id == "gold" { key.to_owned() } else { t(key) },
                    kind,
                    size,
                    if id == "nye" {
                        "nye new year midnight countdown fireworks"
                    } else {
                        id
                    },
                )
            } else {
                let e = &self.remote[i - BUILTINS.len()];
                if !self.all_sizes && !e.fits(wall) {
                    continue;
                }
                (e.name.clone(), e.kind.as_str(), e.size, e.tags.as_str())
            };
            let group = t(KINDS.iter().find(|(k, _)| *k == kind).unwrap().1);
            let terms =
                format!("{name} {tags} {group} {kind} {}x{}", dims.0, dims.1).to_lowercase();
            if (self.category.is_empty() || kind == self.category)
                && self
                    .filter
                    .to_lowercase()
                    .split_whitespace()
                    .all(|s| terms.contains(s))
            {
                items.push((i, name, kind.to_owned(), dims, group));
            }
        }
        if items.is_empty() {
            ui.weak(t("gallery-empty"));
            return Ok(());
        }
        if !items.iter().any(|e| e.0 == self.choice) {
            self.choice = items[0].0;
        }
        let wide = ui.available_width() >= 690.;
        let local_title = t("gallery-offline");
        let remote_title = t("gallery-web");
        let select = |ui: &mut Ui, choice: &mut usize| {
            let list = |ui: &mut Ui, index: &mut usize| {
                let mut local = None;
                for (i, name, kind, dims, group) in &items {
                    let included = *i < BUILTINS.len();
                    if local != Some(included) {
                        ui.weak(if included {
                            &local_title
                        } else {
                            &remote_title
                        });
                        local = Some(included);
                    }
                    let mut label = name.clone();
                    if kind == "playlist" {
                        label.push_str(&format!(" · {group}"));
                    }
                    if !included && kind != "style" {
                        label.push_str(&format!(" · {}×{}", dims.0, dims.1));
                    }
                    let row = egui::Button::selectable(*index == *i, label)
                        .min_size(egui::vec2(ui.available_width(), 26.))
                        .truncate();
                    if ui
                        .add(row)
                        .on_hover_text(format!("{name} · {group}"))
                        .clicked()
                    {
                        *index = *i;
                    }
                }
            };
            if wide {
                ui.set_width(206.);
                egui::ScrollArea::vertical()
                    .id_salt("pack-list")
                    .max_height(ui.available_height().clamp(220., 650.))
                    .show(ui, |ui| list(ui, choice));
            } else {
                egui::ComboBox::from_id_salt("library-entry")
                    .width(ui.available_width())
                    .selected_text(&items.iter().find(|e| e.0 == *choice).unwrap().1)
                    .show_ui(ui, |ui| list(ui, choice));
            }
        };
        let details = |ui: &mut Ui, this: &mut Library, editor: &mut Editor| {
            if this.choice != before {
                this.preview = None;
                this.style = None;
            }
            let (i, name, kind, dims, group) = items.iter().find(|e| e.0 == this.choice).unwrap();
            ui.strong(format!("{name} · {group} · {} × {}", dims.0, dims.1));
            this.details(ui, editor, *i, name.clone(), kind, *dims)
        };
        if wide {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| select(ui, &mut self.choice));
                ui.separator();
                ui.vertical(|ui| details(ui, self, editor)).inner
            })
            .inner
        } else {
            select(ui, &mut self.choice);
            details(ui, self, editor)
        }
    }

    fn details(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        i: usize,
        name: String,
        kind: &str,
        size: (u32, u32),
    ) -> Result<()> {
        let t = |k| editor.lang.t(k);
        let can_import =
            self.task.is_none() && !editor.profiles.editing() && editor.profiles.owns_lock();
        if let Some(&(id, _, _)) = BUILTINS.get(i) {
            let config = self.custom.get_or_insert_with(|| Celebration {
                greeting: t("gallery-wish"),
                ..Default::default()
            });
            if matches!(id, "nye" | "finale") {
                let old = config.clone();
                ui.collapsing(t("gallery-custom"), |ui| {
                    if matches!(size, (64, 16) | (32, 32)) {
                        ui.checkbox(&mut config.panel_loops, t("gallery-loops"));
                    }
                    if id == "nye" {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(t("gallery-msg"));
                            ui.add(
                                egui::TextEdit::singleline(&mut config.greeting)
                                    .char_limit(96)
                                    .desired_width(180.),
                            );
                            ui.color_edit_button_srgb(&mut config.color)
                                .on_hover_text(t("gallery-tint"));
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(t("gallery-finale"));
                            ui.add(
                                egui::DragValue::new(&mut config.minutes)
                                    .range(1..=60)
                                    .suffix(" min"),
                            );
                            ui.checkbox(&mut config.protect, t("calendar-protect"));
                        });
                    }
                });
                if *config != old {
                    self.preview = None;
                }
            }
            let demo = if id == "gold" { "nye" } else { id };
            if self.preview.as_ref().is_none_or(|p| p.size != size) {
                self.preview = Some(Preview::new(&editor.registry, config, demo, size)?);
            }
            let preview = self.preview.as_mut().unwrap();
            let test = preview.testing.as_ref().and_then(std::sync::Weak::upgrade);
            if preview.testing.is_some() && test.is_none() {
                preview.seek(MIDNIGHT - 15_000);
            }
            let elapsed = test
                .map_or_else(
                    || preview.started.elapsed(),
                    |clock| clock.elapsed().unwrap_or_default(),
                )
                .as_millis() as u64;
            let at = if preview.testing.is_some() && elapsed >= 30_000 {
                MIDNIGHT + 60_000 + (elapsed - 30_000) % (preview.duration - MIDNIGHT - 60_000)
            } else {
                (preview.offset + elapsed) % preview.duration
            };
            display(ui, &mut editor.preview.leds, size, preview.frame(at));
            if id == "nye" {
                ui.horizontal_wrapped(|ui| -> Result<()> {
                    if ui.button(t("gallery-rehearse")).clicked() {
                        preview.seek(MIDNIGHT - 15_000);
                    }
                    let stages = [
                        (0, "23:00"),
                        (3_300_000, "23:55"),
                        (3_540_000, "23:59"),
                        (MIDNIGHT - 10_000, "23:59:50"),
                        (MIDNIGHT, "00:00"),
                        (MIDNIGHT + 15_000, "00:00:15"),
                        (MIDNIGHT + 60_000, "00:01"),
                    ];
                    let active = stages.iter().rev().find(|(ms, _)| *ms <= at).unwrap().1;
                    egui::ComboBox::from_id_salt("nye-stage")
                        .selected_text(active)
                        .show_ui(ui, |ui| {
                            for (ms, title) in stages {
                                if ui.selectable_label(title == active, title).clicked() {
                                    preview.seek(ms);
                                }
                            }
                        });
                    if ui
                        .add_enabled(
                            rehearsal::ready(editor),
                            egui::Button::new(t("stream-test-led")),
                        )
                        .on_disabled_hover_text(t("gallery-test-hint"))
                        .on_hover_text(t("gallery-test-hint"))
                        .clicked()
                    {
                        let clock = rehearsal::start(editor, config, size)?;
                        preview.seek(MIDNIGHT - 15_000);
                        preview.testing = Some(std::sync::Arc::downgrade(&clock));
                    }
                    Ok(())
                })
                .inner?;
            } else if ui.button(t("gallery-reset")).clicked() {
                preview.seek(0);
            }
            if id != "nye" {
                ui.weak(t("gallery-hint"));
            }
            ui.separator();
            if ui
                .add_enabled(
                    can_import,
                    egui::Button::new(t("gallery-import")).selected(true),
                )
                .clicked()
            {
                let bytes = if id == "gold" {
                    crate::settings::gallery_style(&name)?
                } else {
                    let (doc, scope) = config.pack(id, size, Local::now().year() + 1);
                    package::encode(&doc, &scope)?
                };
                return self.open(editor, name, kind, size, bytes);
            }
        } else {
            let entry = &self.remote[i - BUILTINS.len()];
            entry.display(ui, &mut editor.preview.leds);
            ui.label(format!("{} · v{}", entry.tags, entry.revision));
            if self
                .versions
                .as_ref()
                .and_then(|m| m.get(&entry.id))
                .is_some_and(|v| *v < entry.revision)
            {
                ui.strong(t("gallery-update"));
            }
            if ui
                .add_enabled(can_import, egui::Button::new(t("gallery-import")))
                .clicked()
            {
                let entry = entry.clone();
                let root = editor
                    .profiles
                    .root
                    .clone()
                    .context("Profiles unavailable")?;
                let merge = editor.profiles.managed && entry.fits(editor.doc.wall()?.size());
                self.start(move || entry.download(&root, merge));
            }
        }
        if let Some((name, _)) = &self.style {
            ui.label(format!("{} · {name}", t("gallery-styles")));
            if ui.button(t("gallery-use")).clicked() {
                let (name, bytes) = self.style.take().unwrap();
                editor.import_gallery_style(&name, &bytes)?;
                if let Some(rev) = self.style_revision.take() {
                    self.record(editor.profiles.root.as_deref(), rev);
                }
                self.status = format!("{} · {name}", editor.lang.t("gallery-styles"));
            }
        }
        Ok(())
    }
}

impl super::Profiles {
    pub(crate) fn reset_submission(&mut self) {
        self.library.publisher = None;
    }

    pub(super) fn exporting_submission(&self) -> bool {
        self.library
            .publisher
            .as_ref()
            .is_some_and(publish::Wizard::exporting)
    }
}

impl Editor {
    pub(crate) fn library_ui(&mut self, ui: &mut Ui) {
        let mut library = std::mem::take(&mut self.profiles.library);
        if let Err(e) = library.poll(self, ui).and_then(|()| library.show(ui, self)) {
            ui.colored_label(ui.visuals().error_fg_color, format!("{e:#}"));
            library.status = format!("{e:#}");
        }
        self.profiles.library = library;
    }
}
