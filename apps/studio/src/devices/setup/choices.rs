use super::{Editor, I18n, Preferences, Project};
use crate::{Tab, audio};
use anyhow::{Context, Result};
use eframe::egui::Ui;
use pixel_core::Scene;

const STARTERS: [&str; 8] = [
    audio::ID,
    "clock",
    "date",
    "text",
    "heart",
    "fire",
    "rainbow",
    "matrix",
];

pub(super) struct Choices {
    pub sample: bool,
    pub preset: bool,
    scenes: Vec<&'static str>,
    hidden: Vec<Tab>,
    football: Option<bool>,
    monitor: bool,
    top: bool,
    leds: bool,
    grid: bool,
    bounds: bool,
    pending: bool,
    tray: bool,
    #[cfg(windows)]
    pub(super) sign_in: crate::signin::Options,
}

impl Choices {
    pub fn new(editor: &Editor, first: bool) -> Self {
        let options = &editor.settings.defaults;
        Self {
            sample: false,
            preset: first,
            scenes: Vec::new(),
            hidden: options.hidden_tabs.clone(),
            football: None,
            monitor: options.monitor,
            top: options.monitor_top,
            leds: options.monitor_leds,
            grid: editor.grid,
            bounds: editor.preview.bounds,
            pending: options.show_pending,
            tray: options.close_to_tray,
            #[cfg(windows)]
            sign_in: crate::signin::Options::load(),
        }
    }

    pub fn scenes(&mut self, ui: &mut Ui, editor: &Editor, lang: &I18n) {
        ui.label(lang.t("setup-scenes-hint"));
        ui.add_space(4.);
        ui.columns(2, |cols| {
            for (i, kind) in STARTERS.iter().copied().enumerate() {
                let Some(source) = editor.registry.get(kind) else {
                    continue;
                };
                let mut selected = self.scenes.contains(&kind);
                if cols[i % 2]
                    .checkbox(&mut selected, lang.t(source.title))
                    .changed()
                {
                    if selected {
                        self.scenes.push(kind);
                    } else {
                        self.scenes.retain(|id| *id != kind);
                    }
                }
            }
        });
        if self.scenes.contains(&audio::ID) {
            ui.weak(lang.t("setup-audio"));
        }
        if editor.doc == Project::default() {
            ui.separator();
            ui.checkbox(&mut self.sample, lang.t("setup-sample"));
        }
    }

    pub fn plugins(&mut self, ui: &mut Ui, lang: &I18n, live: bool) {
        ui.label(lang.t("setup-plugins-hint"));
        ui.add_space(4.);
        for tab in Tab::PLUGINS {
            let hint = match tab {
                Tab::Football => "setup-football",
                Tab::Stream => "setup-events",
                Tab::Drawing => "setup-art",
                Tab::Widgets => "setup-widgets",
                Tab::Schedule => "setup-schedule",
                _ => continue,
            };
            let mut shown = !self.hidden.contains(&tab);
            ui.horizontal_wrapped(|ui| {
                if ui.checkbox(&mut shown, lang.t(tab.key())).changed() {
                    if shown {
                        self.hidden.retain(|t| *t != tab);
                    } else {
                        self.hidden.push(tab);
                    }
                }
                ui.weak(lang.t(hint));
            });
            if shown && tab == Tab::Football {
                ui.indent("football", |ui| {
                    let mut enabled = self.football.unwrap_or(live);
                    if ui.checkbox(&mut enabled, lang.t("live-enable")).changed() {
                        self.football = Some(enabled);
                    }
                });
            }
        }
        ui.separator();
        ui.weak(lang.t("setup-services"));
    }

    pub fn options(&mut self, ui: &mut Ui, editor: &Editor, lang: &I18n, preset: bool) {
        let t = |key| lang.t(key);
        #[cfg(windows)]
        {
            self.sign_in
                .controls(ui, lang, editor.settings.tray_available);
            ui.separator();
        }
        ui.strong(t("preview"));
        if preset {
            ui.checkbox(
                &mut self.preset,
                format!("{} · BK-Light 64 × 16", t("settings-panel-look")),
            )
            .on_hover_text(t("settings-vivid-hint"));
        }
        ui.checkbox(&mut self.monitor, t("panel-monitor"));
        ui.add_enabled_ui(self.monitor, |ui| {
            ui.indent("monitor", |ui| {
                ui.checkbox(&mut self.top, t("monitor-top"))
                    .on_hover_text(t("monitor-top-hint"));
                ui.checkbox(&mut self.leds, t("monitor-leds"));
            });
        });
        ui.checkbox(&mut self.pending, t("preview-pending"))
            .on_hover_text(t("preview-pending-hint"));
        ui.separator();
        ui.strong(t("setup-workspace"));
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.grid, t("grid"))
                .on_hover_text(t("settings-grid"));
            ui.checkbox(&mut self.bounds, t("canvas-bounds"));
            if editor.settings.tray_available {
                ui.checkbox(&mut self.tray, t("settings-tray"))
                    .on_hover_text(t("settings-tray-hint"));
            }
        });
    }

    pub fn review(&self, ui: &mut Ui, editor: &Editor, lang: &I18n) {
        let mut scenes: Vec<_> = self
            .scenes
            .iter()
            .filter_map(|kind| editor.registry.get(kind))
            .map(|source| lang.t(source.title))
            .collect();
        if self.sample {
            scenes.push("North Pole".to_owned());
        }
        let plugins = Tab::PLUGINS
            .into_iter()
            .filter(|tab| !self.hidden.contains(tab))
            .map(|tab| lang.t(tab.key()))
            .collect::<Vec<_>>();
        for (key, items) in [("scenes", scenes), ("plugins", plugins)] {
            if !items.is_empty() {
                ui.separator();
                ui.strong(lang.t(key));
                ui.label(items.join("  ·  "));
            }
        }
        ui.separator();
    }

    pub fn insert(
        &self,
        editor: &Editor,
        next: &mut Project,
        lang: &I18n,
    ) -> Result<Option<String>> {
        let size = next.wall()?.size();
        let mut first = None;
        for kind in &self.scenes {
            let source = editor.registry.get(kind).context("Unknown source")?;
            let layer = editor
                .source_layer(kind, size, lang.locale())
                .context("Missing source")?;
            let scene = Scene {
                name: lang.t(source.title),
                layers: vec![layer],
            };
            let id = find_or_insert(next, scene);
            first.get_or_insert(id);
        }
        Ok(first)
    }

    pub fn apply(&self, editor: &mut Editor, prefs: &mut Preferences) {
        let options = &mut editor.settings.defaults;
        options.monitor = self.monitor;
        options.monitor_leds = self.leds;
        options.monitor_top = self.top;
        options.show_pending = self.pending;
        options.close_to_tray = self.tray;
        options.bounds = self.bounds;
        editor.preview.bounds = self.bounds;
        options.hidden_tabs.clone_from(&self.hidden);
        prefs.editor = options.clone();
        prefs.sync_tabs();
        editor.grid = self.grid;
        prefs.grid = self.grid;
        if let Some(enabled) = self.football
            && editor.live_match.options.enabled != enabled
        {
            editor.live_match.options.enabled = enabled;
            editor.live_match.apply();
            prefs.football = editor.live_match.options.clone();
        }
    }
}

fn find_or_insert(project: &mut Project, mut scene: Scene) -> String {
    let base = scene.name.clone();
    for index in 2.. {
        let Some((id, existing)) = project.scenes.iter().find(|(_, s)| s.name == scene.name) else {
            break;
        };
        if existing == &scene
            && !project.schedule.references(id)
            && crate::scenes::references(project, id).next().is_none()
        {
            return id.clone();
        }
        scene.name = format!("{base} {index}");
    }
    project.insert_scene(scene)
}

#[test]
fn starters_preserve_user_scenes_and_never_change_the_playlist() -> Result<()> {
    let mut project = super::sample_project()?;
    let scene = Scene {
        name: "Audio EQ".into(),
        layers: vec![pixel_core::Layer::new(audio::ID, serde_json::json!({}))],
    };
    let old = project.add_scene(scene.clone(), 8000);
    let playlists = project.playlists.clone();
    let new = find_or_insert(&mut project, scene.clone());
    assert_ne!(old, new);
    assert_eq!(find_or_insert(&mut project, scene), new);
    assert_eq!(project.scenes[&new].name, "Audio EQ 2");
    assert!(project.scenes[&old].layers[0].visible);
    assert_eq!(project.playlists, playlists);
    Ok(())
}
