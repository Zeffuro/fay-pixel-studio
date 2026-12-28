use crate::{Editor, i18n::Language};
use directories::ProjectDirs;
use eframe::egui::{self, Ui};
use egui_dock::{DockState, NodeIndex, TabViewer};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const MAX_WORKSPACE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
    Playlist,
    Layers,
    Stage,
    Football,
    Inspector,
    Outputs,
    Timeline,
    Scenes,
    Stream,
    Widgets,
    Schedule,
    Drawing,
    Assets,
    Broadcast,
    OutputInspector,
    Preflight,
    Library,
}

impl Tab {
    const TOOLS: [Self; 5] = [
        Self::Library,
        Self::Assets,
        Self::Broadcast,
        Self::OutputInspector,
        Self::Preflight,
    ];

    pub const PLUGINS: [Self; 5] = [
        Self::Football,
        Self::Stream,
        Self::Widgets,
        Self::Schedule,
        Self::Drawing,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Scenes => "scenes",
            Self::Playlist => "playlist",
            Self::Layers => "layers",
            Self::Stage => "stage",
            Self::Drawing => "art-edit",
            Self::Assets => "assets-title",
            Self::Broadcast => "obs-title",
            Self::OutputInspector => "output-inspector",
            Self::Preflight => "preflight-title",
            Self::Library => "gallery-title",
            Self::Football => "football",
            Self::Stream => "stream-title",
            Self::Widgets => "board-title",
            Self::Schedule => "schedule",
            Self::Inspector => "inspector",
            Self::Outputs => "outputs",
            Self::Timeline => "timeline",
        }
    }
}

pub fn layout() -> DockState<Tab> {
    let mut dock = DockState::new(vec![
        Tab::Stage,
        Tab::Schedule,
        Tab::Football,
        Tab::Stream,
        Tab::Widgets,
        Tab::Drawing,
    ]);
    let tree = dock.main_surface_mut();
    let [center, left] =
        tree.split_left(NodeIndex::root(), 0.205, vec![Tab::Scenes, Tab::Playlist]);
    tree.split_below(left, 0.61, vec![Tab::Layers]);
    let [center, _] = tree.split_right(center, 0.716, vec![Tab::Inspector, Tab::Outputs]);
    tree.split_below(center, 0.72, vec![Tab::Timeline]);
    dock
}

#[derive(Serialize, Deserialize)]
pub struct Preferences {
    #[serde(default)]
    pub setup_pending: bool,
    #[serde(default)]
    pub placement: crate::placement::Placement,
    #[serde(default)]
    pub stream: crate::stream::Rules,
    #[serde(default)]
    pub audio: crate::audio::Options,
    #[serde(default)]
    pub football: crate::football::feed::Options,
    #[serde(default)]
    pub archive: crate::football::archive::Playback,
    #[serde(default)]
    pub editor: crate::settings::EditorDefaults,
    #[serde(default)]
    pub spacing: crate::preview::led::Spacing,
    pub language: Language,
    pub grid: bool,
    pub dock: DockState<Tab>,
}

impl Preferences {
    pub fn sync_tabs(&mut self) -> Option<()> {
        self.editor
            .hidden_tabs
            .retain(|tab| Tab::PLUGINS.contains(tab));
        for tab in Tab::PLUGINS {
            let path = self.dock.find_tab(&tab);
            if self.editor.hidden_tabs.contains(&tab) {
                if let Some(path) = path {
                    self.dock.remove_tab(path)?;
                }
            } else if path.is_none() {
                let stage = self.dock.find_tab(&Tab::Stage)?;
                self.dock.leaf_mut(stage.node_path()).ok()?.tabs.push(tab);
            }
        }
        Some(())
    }

    pub fn activate(&mut self, tab: Tab) {
        if self.editor.hidden_tabs.contains(&tab) {
            self.editor.hidden_tabs.retain(|t| *t != tab);
            self.sync_tabs();
        }
        if let Some(path) = self.dock.find_tab(&tab) {
            let _ = self.dock.set_active_tab(path);
        } else if Tab::TOOLS.contains(&tab)
            && let Some(stage) = self.dock.find_tab(&Tab::Stage)
            && let Ok(leaf) = self.dock.leaf_mut(stage.node_path())
        {
            leaf.insert_tab(stage.tab.0 + 1, tab);
            leaf.scroll = 0.;
        }
    }

    pub fn scenes_active(&self) -> bool {
        self.dock.find_tab(&Tab::Scenes).is_some_and(|path| {
            self.dock
                .leaf(path.node_path())
                .is_ok_and(|leaf| leaf.active == path.tab)
        })
    }

    pub fn localize(&mut self, lang: &crate::i18n::I18n) {
        let menu = &mut self.dock.translations.tab_context_menu;
        menu.close_button = lang.t("dock-close");
        menu.eject_button = lang.t("dock-eject");
        let leaf = &mut self.dock.translations.leaf;
        leaf.close_button_disabled_tooltip = lang.t("dock-required");
        leaf.close_all_button = lang.t("dock-close-all");
        leaf.close_all_button_disabled_tooltip = lang.t("dock-required");
        leaf.close_all_button_menu_hint = lang.t("dock-close-menu");
        leaf.close_all_button_modifier_hint = lang.t("dock-close-key");
        leaf.close_all_button_modifier_menu_hint = lang.t("dock-close-both");
        leaf.minimize_button = lang.t("dock-minimize");
        leaf.minimize_button_menu_hint = lang.t("dock-min-menu");
        leaf.minimize_button_modifier_hint = lang.t("dock-min-key");
        leaf.minimize_button_modifier_menu_hint = lang.t("dock-min-both");
    }

    fn path() -> Option<PathBuf> {
        let dir = ProjectDirs::from("", "Fay", "Fay Pixel Studio Rust")?;
        Some(dir.config_dir().join("workspace-v1.ron"))
    }
    fn decode(bytes: &[u8]) -> Option<Self> {
        let mut saved: Self = ron::de::from_bytes(bytes).ok()?;
        saved.sync_tabs()?;
        let defaults = layout();
        if saved.dock.find_tab(&Tab::Scenes).is_none() {
            let playlist = saved.dock.find_tab(&Tab::Playlist)?;
            let was_default = saved.dock.iter_all_tabs().all(|(path, tab)| {
                defaults
                    .find_tab(tab)
                    .is_some_and(|p| p.node_path() == path.node_path())
            });
            let leaf = saved.dock.leaf_mut(playlist.node_path()).ok()?;
            leaf.tabs.insert(playlist.tab.0, Tab::Scenes);
            if !was_default && leaf.active.0 >= playlist.tab.0 {
                leaf.active.0 = leaf.active.0.checked_add(1)?;
            }
        }
        let tabs: Vec<_> = saved.dock.iter_all_tabs().map(|(_, t)| *t).collect();
        let expected = defaults
            .iter_all_tabs()
            .map(|(_, t)| *t)
            .filter(|t| !saved.editor.hidden_tabs.contains(t))
            .chain(Tab::TOOLS.into_iter().filter(|t| tabs.contains(t)))
            .collect::<Vec<_>>();
        (tabs.len() == expected.len() && expected.iter().all(|t| tabs.contains(t))).then_some(saved)
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|path| {
                if std::fs::metadata(&path).ok()?.len() > MAX_WORKSPACE_BYTES {
                    return None;
                }
                Self::decode(&std::fs::read(path).ok()?)
            })
            .unwrap_or_else(|| Self {
                setup_pending: Self::path()
                    .is_some_and(|path| matches!(path.try_exists(), Ok(false))),
                placement: Default::default(),
                audio: Default::default(),
                football: Default::default(),
                archive: Default::default(),
                stream: Default::default(),
                language: Language::System,
                grid: false,
                dock: layout(),
                spacing: Default::default(),
                editor: Default::default(),
            })
    }
    pub fn save(&self) -> anyhow::Result<()> {
        if let Some(path) = Self::path() {
            std::fs::create_dir_all(path.parent().unwrap())?;
            let data = ron::to_string(self)?;
            anyhow::ensure!(
                data.len() as u64 <= MAX_WORKSPACE_BYTES,
                "Workspace exceeds 8 MiB"
            );
            pixel_show::atomic_write(&path, data.as_bytes())?;
        }
        Ok(())
    }
}

impl TabViewer for Editor {
    type Tab = Tab;
    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        let mut title = self.lang.t(tab.key());
        if *tab == Tab::Drawing && self.pixels.is_some() {
            title.push_str(" *");
        }
        title.into()
    }
    fn id(&mut self, tab: &mut Tab) -> egui::Id {
        egui::Id::new(*tab)
    }
    fn on_tab_button(&mut self, tab: &mut Tab, response: &egui::Response) {
        self.drops
            .hit(*tab, response.layer_id, response.interact_rect);
        if response.clicked() {
            if let Some(edit) = &mut self.pixels {
                edit.project_input = *tab != Tab::Drawing;
            }
            match tab {
                Tab::Scenes => self.show_scenes(),
                Tab::Playlist => self.show_playlist(),
                _ => {}
            }
        }
    }
    fn is_closeable(&self, tab: &Tab) -> bool {
        Tab::TOOLS.contains(tab)
    }
    fn scroll_bars(&self, _: &Tab) -> [bool; 2] {
        [false, false]
    }
    fn ui(&mut self, ui: &mut Ui, tab: &mut Tab) {
        if ui.input(|i| i.pointer.any_pressed())
            && ui.ui_contains_pointer()
            && let Some(edit) = &mut self.pixels
        {
            edit.project_input = *tab != Tab::Drawing;
        }
        self.drops
            .hit(*tab, ui.layer_id(), ui.max_rect().intersect(ui.clip_rect()));
        egui::Frame::NONE.inner_margin(10).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().interact_size.y = 23.;
            ui.spacing_mut().item_spacing = egui::vec2(6., 6.);
            ui.spacing_mut().button_padding = egui::vec2(7., 4.);
            match tab {
                Tab::Stage => self.stage(ui),
                Tab::Assets => self.asset_browser(ui),
                Tab::Football => self.football_ui(ui),
                Tab::Stream => self.stream_ui(ui),
                Tab::Drawing => self.drawing_ui(ui),
                Tab::Timeline => self.timeline(ui),
                _ => {
                    if *tab == Tab::Widgets {
                        ui.spacing_mut().scroll.floating = false;
                    }
                    egui::ScrollArea::vertical()
                        .id_salt(*tab)
                        .auto_shrink([false, false])
                        .show(ui, |ui| match tab {
                            Tab::Scenes => self.scenes_ui(ui),
                            Tab::Playlist => self.playlist_ui(ui),
                            Tab::Layers => self.layers_ui(ui),
                            Tab::Inspector => self.properties(ui),
                            Tab::Outputs => self.displays(ui),
                            Tab::Widgets => self.widgets_ui(ui),
                            Tab::Schedule => self.schedule_ui(ui),
                            Tab::OutputInspector => self.output_inspector_ui(ui),
                            Tab::Preflight => self.preflight_ui(ui),
                            Tab::Library => self.library_ui(ui),
                            Tab::Broadcast => {
                                let size = self.doc.wall().map(|w| w.size()).unwrap_or((64, 16));
                                if let Some(enabled) = self.broadcast.ui(
                                    ui,
                                    &self.lang,
                                    size,
                                    &self.doc,
                                    self.profiles.obs_path(),
                                ) {
                                    self.settings.defaults.obs_source = enabled;
                                    self.settings.mark_dirty();
                                }
                            }
                            _ => unreachable!(),
                        });
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::I18n;

    #[test]
    fn old_layout_keeps_detached_canvas_active_tab_and_preferences() {
        let mut dock = DockState::new(vec![
            Tab::Playlist,
            Tab::Layers,
            Tab::Outputs,
            Tab::Inspector,
        ]);
        dock.add_window(vec![Tab::Stage, Tab::Timeline]);
        let timeline = dock.find_tab(&Tab::Timeline).unwrap();
        dock.set_active_tab(timeline).unwrap();
        let prefs = Preferences {
            setup_pending: false,
            placement: Default::default(),
            audio: Default::default(),
            football: Default::default(),
            archive: Default::default(),
            stream: Default::default(),
            language: Language::Dutch,
            grid: true,
            dock,
            spacing: Default::default(),
            editor: Default::default(),
        };
        let decode =
            |prefs: &Preferences| Preferences::decode(ron::to_string(prefs).unwrap().as_bytes());
        let mut loaded = decode(&prefs).unwrap();
        assert_eq!(loaded.language, Language::Dutch);
        assert!(loaded.grid);
        assert_eq!(loaded.dock.find_tab(&Tab::Timeline), Some(timeline));
        let leaf = loaded.dock.leaf(timeline.node_path()).unwrap();
        assert_eq!(
            leaf.tabs,
            [
                Tab::Stage,
                Tab::Timeline,
                Tab::Football,
                Tab::Stream,
                Tab::Widgets,
                Tab::Schedule,
                Tab::Drawing
            ]
        );
        assert_eq!(leaf.active, timeline.tab);
        let playlist = loaded.dock.find_tab(&Tab::Playlist).unwrap();
        let leaf = loaded.dock.leaf(playlist.node_path()).unwrap();
        assert_eq!(
            leaf.tabs,
            [
                Tab::Scenes,
                Tab::Playlist,
                Tab::Layers,
                Tab::Outputs,
                Tab::Inspector
            ]
        );
        assert_eq!(leaf.active, playlist.tab);
        assert!(!loaded.scenes_active());
        assert_eq!(decode(&loaded).unwrap().dock.iter_all_tabs().count(), 12);
        loaded.editor.hidden_tabs = vec![Tab::Stream, Tab::Stage, Tab::Schedule];
        loaded.sync_tabs().unwrap();
        let mut loaded = decode(&loaded).unwrap();
        assert!(loaded.dock.find_tab(&Tab::Stage).is_some());
        assert!(loaded.dock.find_tab(&Tab::Stream).is_none());
        loaded.activate(Tab::Stream);
        let mut loaded = decode(&loaded).unwrap();
        let path = loaded.dock.find_tab(&Tab::Stream).unwrap();
        assert_eq!(loaded.dock.leaf(path.node_path()).unwrap().active, path.tab);
        assert!(loaded.dock.find_tab(&Tab::Schedule).is_none());
        loaded
            .dock
            .leaf_mut(timeline.node_path())
            .unwrap()
            .tabs
            .push(Tab::Football);
        assert!(decode(&loaded).is_none());
    }

    #[test]
    fn migration_opens_scenes_only_in_the_original_playlist_pane() {
        let mut prefs = Preferences {
            setup_pending: false,
            placement: Default::default(),
            audio: Default::default(),
            football: Default::default(),
            archive: Default::default(),
            stream: Default::default(),
            language: Language::English,
            grid: false,
            dock: layout(),
            spacing: Default::default(),
            editor: Default::default(),
        };
        let scenes = prefs.dock.find_tab(&Tab::Scenes).unwrap();
        prefs
            .dock
            .leaf_mut(scenes.node_path())
            .unwrap()
            .tabs
            .remove(0);
        let decode =
            |prefs: &Preferences| Preferences::decode(ron::to_string(prefs).unwrap().as_bytes());
        let mut loaded = decode(&prefs).unwrap();
        assert!(loaded.scenes_active());
        let playlist = loaded.dock.find_tab(&Tab::Playlist).unwrap();
        assert_eq!(playlist.node_path(), scenes.node_path());
        loaded.dock.set_active_tab(playlist).unwrap();
        assert!(!decode(&loaded).unwrap().scenes_active());
        loaded
            .dock
            .leaf_mut(scenes.node_path())
            .unwrap()
            .tabs
            .push(Tab::Scenes);
        assert!(decode(&loaded).is_none());
        let stage = prefs.dock.find_tab(&Tab::Stage).unwrap();
        prefs
            .dock
            .leaf_mut(stage.node_path())
            .unwrap()
            .tabs
            .remove(stage.tab.0);
        prefs.dock.add_window(vec![Tab::Stage]);
        let restored = decode(&prefs).unwrap();
        assert!(!restored.scenes_active());
        assert_eq!(
            restored.dock.find_tab(&Tab::Stage),
            prefs.dock.find_tab(&Tab::Stage)
        );
    }

    fn example() -> Preferences {
        Preferences {
            setup_pending: true,
            placement: Default::default(),
            audio: Default::default(),
            football: Default::default(),
            archive: Default::default(),
            stream: Default::default(),
            language: Language::Dutch,
            grid: false,
            dock: layout(),
            spacing: Default::default(),
            editor: Default::default(),
        }
    }

    #[test]
    fn tools_open_once_restore_detached_and_close_without_changing_required_tabs() {
        let decode =
            |prefs: &Preferences| Preferences::decode(ron::to_string(prefs).unwrap().as_bytes());
        let mut prefs = decode(&example()).unwrap();
        let stage = prefs.dock.find_tab(&Tab::Stage).unwrap();
        for tab in Tab::TOOLS {
            assert!(prefs.dock.find_tab(&tab).is_none());
            prefs.activate(tab);
            prefs.activate(tab);
            let path = prefs.dock.find_tab(&tab).unwrap();
            assert_eq!(path.node_path(), stage.node_path());
            assert_eq!(prefs.dock.leaf(path.node_path()).unwrap().active, path.tab);
            prefs = decode(&prefs).unwrap();
        }
        let path = prefs.dock.find_tab(&Tab::Assets).unwrap();
        prefs.dock.remove_tab(path).unwrap();
        prefs.dock.add_window(vec![Tab::Assets]);
        let detached = prefs.dock.find_tab(&Tab::Assets).unwrap();
        let mut prefs = decode(&prefs).unwrap();
        prefs.activate(Tab::Assets);
        assert_eq!(prefs.dock.find_tab(&Tab::Assets), Some(detached));
        let obs = prefs.dock.find_tab(&Tab::Broadcast).unwrap();
        prefs.dock.remove_tab(obs).unwrap();
        let mut prefs = decode(&prefs).unwrap();
        assert!(prefs.dock.find_tab(&Tab::Broadcast).is_none());
        assert_eq!(prefs.dock.find_tab(&Tab::Stage), Some(stage));
        prefs.dock.add_window(vec![Tab::Assets]);
        assert!(decode(&prefs).is_none());
    }

    #[test]
    fn dock_survives_language_change_and_restart() {
        let mut prefs = example();
        let mut lang = I18n::new(prefs.language);
        prefs.localize(&lang);
        let saved = ron::to_string(&prefs).unwrap();
        let previous = saved.replace("setup_pending:true,", "");
        assert_ne!(saved, previous);
        assert!(
            !Preferences::decode(previous.as_bytes())
                .unwrap()
                .setup_pending
        );
        assert!(Preferences::decode(saved.as_bytes()).unwrap().setup_pending);
        let legacy = saved.replacen(
            &format!("placement:{},", ron::to_string(&prefs.placement).unwrap()),
            "",
            1,
        );
        assert_ne!(saved, legacy);
        assert_eq!(
            Preferences::decode(legacy.as_bytes()).unwrap().placement,
            Default::default()
        );
        let mut loaded: Preferences = ron::from_str(&saved).unwrap();
        assert_eq!(loaded.language, Language::Dutch);
        loaded.localize(&I18n::new(loaded.language));
        assert_eq!(
            loaded.dock.translations.tab_context_menu.eject_button,
            "In een los venster openen"
        );
        lang.choice = Language::English;
        loaded.localize(&lang);
        assert_eq!(
            loaded.dock.translations.tab_context_menu.eject_button,
            "Move to a floating window"
        );
        for (_, tab) in prefs.dock.iter_all_tabs() {
            assert_eq!(prefs.dock.find_tab(tab), loaded.dock.find_tab(tab));
        }
    }
}
