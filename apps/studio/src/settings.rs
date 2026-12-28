use crate::{
    Editor, Preferences, Tab,
    drops::DropMode,
    i18n::{I18n, Language},
    startup::Startup,
    theme::{self, Theme},
    workspace,
};
use eframe::egui::{self, RichText, Ui};
use serde::{Deserialize, Serialize};
mod board;
mod catalog;
use catalog::{Category, Setting};
mod styles;
pub(crate) use board::MODES as BOARD_MODES;
pub(crate) use styles::portable::{gallery_style, review_style};
mod text;
mod window;
pub(crate) use window::Destination;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorDefaults {
    pub hotkeys: crate::hotkeys::Options,
    pub updates: crate::updates::Options,
    pub monitor: bool,
    pub monitor_top: bool,
    pub hidden_tabs: Vec<Tab>,
    pub monitor_leds: bool,
    pub drawing_leds: bool,
    pub thumbnail_leds: bool,
    pub show_pending: bool,
    pub scene_canvas: bool,
    pub studio_mode: bool,
    pub studio_transition: pixel_core::Transition,
    pub obs_source: bool,
    pub bounds: bool,
    pub preview_fps: u32,
    pub smooth_repaint: bool,
    pub cue_ms: u64,
    pub media_drop: DropMode,
    pub media_storage: crate::media::Storage,
    pub asset_favorites: std::collections::BTreeSet<String>,
    text: text::TextDefaults,
    styles: styles::Book,
    board: board::Presets,
    widget_opacity: std::collections::BTreeMap<String, u8>,
    pub social: crate::social::Options,
    pub music: crate::music::Source,
    pub weather: crate::weather::Options,
    pub public_chat: String,
    pub scale_percent: u32,
    pub theme: Theme,
    pub close_to_tray: bool,
    pub keep_slots: bool,
}

impl Default for EditorDefaults {
    fn default() -> Self {
        Self {
            preview_fps: 25,
            hotkeys: Default::default(),
            asset_favorites: Default::default(),
            updates: Default::default(),
            monitor: true,
            monitor_top: false,
            hidden_tabs: Vec::new(),
            monitor_leds: false,
            drawing_leds: false,
            thumbnail_leds: false,
            show_pending: false,
            scene_canvas: true,
            studio_mode: false,
            studio_transition: Default::default(),
            obs_source: false,
            bounds: true,
            smooth_repaint: false,
            cue_ms: 8000,
            media_drop: DropMode::default(),
            media_storage: Default::default(),
            text: Default::default(),
            styles: Default::default(),
            board: Default::default(),
            widget_opacity: Default::default(),
            social: Default::default(),
            music: Default::default(),
            weather: Default::default(),
            public_chat: String::new(),
            scale_percent: 100,
            theme: Theme::default(),
            close_to_tray: true,
            keep_slots: true,
        }
    }
}

impl EditorDefaults {
    fn any_preview_leds(&self) -> bool {
        self.monitor_leds || self.drawing_leds || self.thumbnail_leds
    }

    pub fn normalize(&mut self) {
        self.studio_transition.duration_ms = self.studio_transition.duration_ms.clamp(50, 10_000);
        self.preview_fps = self.preview_fps.clamp(5, 60);
        self.cue_ms = self.cue_ms.clamp(100, 3_600_000);
        self.scale_percent = self.scale_percent.clamp(80, 150);
    }
}

#[derive(Default)]
pub struct Settings {
    pub hotkeys: crate::hotkeys::Shortcuts,
    pub board: Option<&'static str>,
    widgets: board::Widgets,
    style_picker: styles::Picker,
    open: bool,
    pub tray_available: bool,
    #[cfg(windows)]
    sign_in: crate::signin::Options,
    pub defaults: EditorDefaults,
    category: Category,
    scroll_to: Option<Setting>,
    query: String,
    index: Vec<(Category, Setting, String)>,
    index_language: Language,
    focus_search: bool,
    dirty: bool,
    error: Option<String>,
}

impl Settings {
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn new(defaults: EditorDefaults) -> Self {
        Self {
            defaults,
            ..Self::default()
        }
    }

    fn results(&mut self, lang: &I18n) -> Vec<(Category, Setting)> {
        let query = self.query.trim().to_lowercase();
        if query.is_empty() {
            return self
                .category
                .entries()
                .iter()
                .map(|&s| (self.category, s))
                .collect();
        }
        self.search_index(lang)
            .iter()
            .filter(|(_, _, terms)| query.split_whitespace().all(|word| terms.contains(word)))
            .map(|&(category, setting, _)| (category, setting))
            .collect()
    }

    fn search_index(&mut self, lang: &I18n) -> &[(Category, Setting, String)] {
        if self.index.is_empty() || self.index_language != lang.choice {
            self.index.clear();
            self.index_language = lang.choice;
            for category in Category::ALL {
                for &setting in category.entries() {
                    self.index
                        .push((category, setting, setting.search_terms(category, lang)));
                }
            }
        }
        &self.index
    }
}

fn update_startup<T>(
    startup: &mut Startup,
    field: fn(&mut Startup) -> &mut T,
    value: T,
    save: impl FnOnce(&Startup) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut next = startup.clone();
    *field(&mut next) = value;
    save(&next)?;
    *startup = next;
    Ok(())
}

impl Editor {
    fn save_settings(&mut self, prefs: &mut Preferences) {
        prefs.grid = self.grid;
        prefs.spacing = self.preview.leds.spacing;
        prefs.editor = self.settings.defaults.clone();
        prefs.editor.bounds = self.preview.bounds;
        self.settings.dirty = false;
        if self.profiles.owns_lock() {
            self.settings.error = prefs.save().err().map(|error| format!("{error:#}"));
        }
    }

    fn setting_row(&mut self, ui: &mut Ui, prefs: &mut Preferences, setting: Setting) {
        if setting == Setting::Hotkeys {
            self.settings.dirty |=
                self.settings
                    .hotkeys
                    .ui(ui, &self.lang, &mut self.settings.defaults.hotkeys);
            return;
        }
        #[cfg(windows)]
        if setting == Setting::SignIn {
            self.settings
                .sign_in
                .settings(ui, &self.lang, self.settings.tray_available);
            return;
        }
        if setting == Setting::Updates {
            self.updates_ui(ui);
            return;
        }
        if setting == Setting::Priorities {
            self.stream
                .order_ui(ui, &self.lang, &mut self.live_match.options.priorities);
            return;
        }
        if setting == Setting::Deck {
            self.deck.ui(ui, &self.doc, &self.lang);
            return;
        }
        let (title, hint, _) = setting.text();
        if setting == Setting::Styles {
            self.styles_ui(ui);
            return;
        }
        if setting == Setting::TextDefaults {
            ui.strong(self.lang.t(title));
            ui.weak(self.lang.t(hint));
            self.settings
                .text_preferences(ui, &self.lang, &self.registry);
            return;
        }
        let blocked = match setting {
            Setting::Tray if !self.settings.tray_available => Some("settings-tray-unavailable"),
            Setting::Refresh if self.settings.defaults.smooth_repaint => {
                Some("settings-sync-active")
            }
            Setting::Autoplay if self.devices.startup.address.trim().is_empty() => {
                Some("settings-remember")
            }
            Setting::Stream | Setting::Compatible if self.busy() || self.snapshot.playing => {
                Some("settings-in-use")
            }
            Setting::Gap | Setting::Light | Setting::DarkOff | Setting::Bloom | Setting::Vivid
                if !self.preview.leds.spacing.enabled
                    && !self.settings.defaults.any_preview_leds() =>
            {
                Some("settings-enable-gaps")
            }
            _ => None,
        };
        let title = self.lang.t(title);
        let help = self.lang.t(blocked.unwrap_or(hint));
        let width = ui.available_width();
        let draw = |ui: &mut Ui| {
            let label = ui.vertical(|ui| {
                ui.set_width(if width >= 440. { width - 196. } else { width });
                ui.spacing_mut().item_spacing.y = 3.;
                let label = ui
                    .horizontal_wrapped(|ui| {
                        let label = ui.label(RichText::new(title).strong());
                        if blocked.is_none()
                            && self.reset_setting(setting, false)
                            && ui.small_button(self.lang.t("theme-reset")).clicked()
                        {
                            self.reset_setting(setting, true);
                            self.settings.dirty = true;
                            if setting == Setting::Scale {
                                ui.ctx().set_zoom_factor(
                                    self.settings.defaults.scale_percent as f32 / 100.,
                                );
                            }
                        }
                        label
                    })
                    .inner;
                ui.weak(help);
                label.id
            });
            ui.add_enabled_ui(blocked.is_none(), |ui| {
                ui.spacing_mut().slider_width = 106.;
                self.setting_control(ui, prefs, setting)
                    .labelled_by(label.inner);
            });
        };
        if width >= 440. {
            ui.horizontal_top(draw);
        } else {
            ui.vertical(draw);
        }
    }

    fn reset_setting(&mut self, setting: Setting, apply: bool) -> bool {
        fn control<T: PartialEq>(current: &mut T, default: T, apply: bool) -> bool {
            let changed = *current != default;
            if apply {
                *current = default;
            }
            changed
        }
        let defaults = EditorDefaults::default();
        let spacing = crate::preview::led::Spacing::default();
        let leds = &mut self.preview.leds.spacing;
        let editor = &mut self.settings.defaults;
        match setting {
            Setting::Scale => control(&mut editor.scale_percent, defaults.scale_percent, apply),
            Setting::Refresh => control(&mut editor.preview_fps, defaults.preview_fps, apply),
            Setting::Duration => control(&mut editor.cue_ms, defaults.cue_ms, apply),
            Setting::MediaDrop => control(&mut editor.media_drop, defaults.media_drop, apply),
            Setting::MediaStorage => {
                control(&mut editor.media_storage, defaults.media_storage, apply)
            }
            Setting::Bloom => control(&mut leds.bloom, spacing.bloom, apply),
            Setting::Gap => control(&mut leds.gap, spacing.gap, apply),
            Setting::Light => control(&mut leds.light, spacing.light, apply),
            _ => false,
        }
    }

    fn setting_control(
        &mut self,
        ui: &mut Ui,
        prefs: &mut Preferences,
        setting: Setting,
    ) -> egui::Response {
        let defaults = &mut self.settings.defaults;
        let spacing = &mut self.preview.leds.spacing;
        let startup = &mut self.devices.startup;
        let toggle = |ui: &mut Ui, value: &mut bool| {
            ui.checkbox(
                value,
                self.lang.t(if *value {
                    "settings-on"
                } else {
                    "settings-off"
                }),
            )
        };
        let mut startup_toggle = |field: fn(&mut Startup) -> &mut bool| {
            let mut value = *field(startup);
            let response = toggle(ui, &mut value);
            if response.changed() {
                self.settings.error = update_startup(startup, field, value, Startup::save)
                    .err()
                    .map(|error| format!("{error:#}"));
            }
            response
        };
        let response = match setting {
            Setting::Locale => {
                let response = self.lang.picker(ui);
                if prefs.language != self.lang.choice {
                    prefs.language = self.lang.choice;
                    self.lang.install_fonts(ui.ctx());
                    prefs.localize(&self.lang);
                    self.settings.dirty = true;
                }
                response
            }
            Setting::Scale => {
                let previous = defaults.scale_percent;
                let response = egui::ComboBox::from_id_salt("scale")
                    .selected_text(format!("{previous}%"))
                    .width(165.)
                    .show_ui(ui, |ui| {
                        for scale in [80, 90, 100, 110, 125, 150] {
                            ui.selectable_value(
                                &mut defaults.scale_percent,
                                scale,
                                format!("{scale}%"),
                            );
                        }
                    })
                    .response;
                if previous != defaults.scale_percent {
                    ui.ctx()
                        .set_zoom_factor(defaults.scale_percent as f32 / 100.);
                    self.settings.dirty = true;
                }
                response
            }
            Setting::Duration => ui.add_sized(
                [165., 25.],
                egui::DragValue::new(&mut defaults.cue_ms)
                    .speed(50)
                    .range(100..=3_600_000)
                    .suffix(" ms"),
            ),
            #[cfg(windows)]
            Setting::SignIn => unreachable!(),
            Setting::Tray => toggle(ui, &mut defaults.close_to_tray),
            Setting::SceneCanvas => toggle(ui, &mut defaults.scene_canvas),
            Setting::MediaDrop => defaults.media_drop.picker(ui, &self.lang),
            Setting::MediaStorage => defaults.media_storage.picker(ui, &self.lang),
            Setting::KeepSlots => toggle(ui, &mut defaults.keep_slots),
            Setting::Preset => defaults.theme.picker(ui, &self.lang),
            Setting::Color(role) => defaults.theme.color_editor(ui, &self.lang, role),
            Setting::ResetColors => defaults.theme.reset_button(ui, &self.lang),
            Setting::Layout => {
                let response = ui.button(self.lang.t("reset"));
                if response.clicked() {
                    prefs.dock = workspace::layout();
                    prefs.sync_tabs();
                    self.show_scenes();
                    prefs.localize(&self.lang);
                    self.settings.dirty = true;
                }
                response
            }
            Setting::Refresh => {
                ui.add(egui::Slider::new(&mut defaults.preview_fps, 5..=60).suffix(" fps"))
            }
            Setting::Sync => toggle(ui, &mut defaults.smooth_repaint),
            Setting::Grid => toggle(ui, &mut self.grid),
            Setting::Bounds => toggle(ui, &mut self.preview.bounds),
            Setting::Monitor => toggle(ui, &mut defaults.monitor),
            Setting::MonitorTop => toggle(ui, &mut defaults.monitor_top),
            Setting::MonitorLeds => toggle(ui, &mut defaults.monitor_leds),
            Setting::DrawingLeds => toggle(ui, &mut defaults.drawing_leds),
            Setting::ThumbnailLeds => toggle(ui, &mut defaults.thumbnail_leds),
            Setting::ShowPending => toggle(ui, &mut defaults.show_pending),
            Setting::Leds => toggle(ui, &mut spacing.enabled),
            Setting::PanelLook => {
                let mut button = ui.button("BK-Light 64 × 16");
                if button.clicked() {
                    *spacing = crate::preview::led::Spacing::bk_light();
                    button.mark_changed();
                }
                button
            }
            Setting::Bloom => ui.add(egui::Slider::new(&mut spacing.bloom, 0..=100).suffix("%")),
            Setting::DarkOff => toggle(ui, &mut spacing.dark_off),
            Setting::Vivid => toggle(ui, &mut spacing.vivid),
            Setting::Gap => ui.add(egui::Slider::new(&mut spacing.gap, 10..=75).suffix("%")),
            Setting::Light => ui.add(egui::Slider::new(&mut spacing.light, 50..=250).suffix("%")),
            Setting::Autoplay => return startup_toggle(|s| &mut s.autoplay),
            Setting::Updates
            | Setting::Hotkeys
            | Setting::Priorities
            | Setting::Deck
            | Setting::TextDefaults
            | Setting::Styles => {
                unreachable!()
            }
            Setting::Stream => return startup_toggle(|s| &mut s.stream),
            Setting::Compatible => {
                let mut mode = startup.transfer;
                let response = crate::devices::transfer_picker(ui, &self.lang, &mut mode);
                if mode != startup.transfer {
                    self.settings.error =
                        update_startup(startup, |s| &mut s.transfer, mode, Startup::save)
                            .err()
                            .map(|error| format!("{error:#}"));
                }
                return response;
            }
            Setting::Devices => {
                let response = ui.button(self.lang.t("settings-displays"));
                if response.clicked() {
                    self.focus = Some(Tab::Outputs);
                    self.settings.dismiss();
                }
                response
            }
        };
        self.settings.dirty |= response.changed();
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_spans_categories_and_languages_and_preserves_selection() {
        let mut lang = I18n::new(Language::Dutch);
        let mut settings = Settings {
            category: Category::Displays,
            ..Default::default()
        };
        let mut search = |query: &str, language| {
            lang.choice = language;
            settings.query = query.to_string();
            settings
                .results(&lang)
                .into_iter()
                .map(|(_, setting)| setting)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            search("  RASTER  preview ", Language::English),
            [Setting::Grid, Setting::DrawingLeds]
        );
        assert_eq!(search("english", Language::Dutch), [Setting::Locale]);
        assert_eq!(
            search("Größe der Oberfläche", Language::German),
            [Setting::Scale]
        );
        assert_eq!(search("Français", Language::Spanish), [Setting::Locale]);
        assert_eq!(search("ui scale", Language::Dutch), [Setting::Scale]);
        assert_eq!(
            search("indeling herstellen", Language::English),
            [Setting::Layout]
        );
        assert_eq!(
            search("automatic slots", Language::English),
            [Setting::Devices]
        );
        assert_eq!(search("flicker", Language::Dutch), [Setting::Sync]);
        assert_eq!(
            search("  LED   voorbeeldlicht ", Language::English),
            [Setting::Light]
        );
        assert_eq!(
            search("corner led gaps", Language::Dutch),
            [Setting::Monitor, Setting::MonitorLeds]
        );
        assert_eq!(
            search("pixel editor led gaps", Language::English),
            [Setting::DrawingLeds, Setting::ThumbnailLeds]
        );
        assert_eq!(search("autoplay", Language::English), [Setting::Autoplay]);
        #[cfg(windows)]
        {
            assert_eq!(
                search("systeemvak", Language::English),
                [Setting::SignIn, Setting::Tray]
            );
            assert_eq!(
                search("windows startup", Language::Dutch),
                [Setting::SignIn]
            );
        }
        #[cfg(not(windows))]
        assert_eq!(search("systeemvak", Language::English), [Setting::Tray]);
        assert_eq!(search("stream deck", Language::Dutch), [Setting::Deck]);
        assert_eq!(
            search("Twitch priority", Language::Dutch),
            [Setting::Priorities]
        );
        assert_eq!(search("drag drop", Language::Dutch), [Setting::MediaDrop]);
        assert_eq!(
            search("scene canvas jump", Language::Dutch),
            [Setting::SceneCanvas]
        );
        assert_eq!(
            search("import link", Language::Dutch),
            [Setting::MediaStorage]
        );
        assert_eq!(
            search("lettertype scroll", Language::English),
            [Setting::TextDefaults]
        );
        assert_eq!(
            search("altijd vragen", Language::English),
            [Setting::MediaDrop]
        );
        assert_eq!(search("slots quit", Language::Dutch), [Setting::KeepSlots]);
        assert_eq!(
            search("thema dracula", Language::English),
            [Setting::Preset]
        );
        assert_eq!(
            search("theme accent", Language::Dutch),
            [Setting::Color(theme::Role::Accent)]
        );
        assert!(search("overlay autoplay", Language::Dutch).is_empty());
        assert_eq!(search("  ", Language::Dutch), Category::Displays.entries());
    }

    #[test]
    fn editor_defaults_keep_legacy_timing_and_bound_invalid_inputs() {
        let mut saved: EditorDefaults = ron::from_str("(scale_percent:500,preview_fps:0)").unwrap();
        assert_eq!(saved.cue_ms, 8000);
        assert_eq!(saved.media_drop, DropMode::Auto);
        assert_eq!(saved.media_storage, crate::media::Storage::Ask);
        saved.media_storage = crate::media::Storage::Copy;
        saved.media_drop = DropMode::Layer;
        assert!(!saved.smooth_repaint);
        assert!(!saved.show_pending);
        assert!(saved.scene_canvas);
        assert!(!saved.studio_mode);
        assert!(!saved.obs_source);
        saved.obs_source = true;
        saved.scene_canvas = false;
        assert!(!saved.any_preview_leds());
        saved.drawing_leds = true;
        saved.monitor_leds = true;
        assert!(saved.any_preview_leds() && !saved.thumbnail_leds);
        assert!(saved.keep_slots && saved.close_to_tray);
        assert_eq!(saved.theme, Theme::default());
        saved.keep_slots = false;
        saved.close_to_tray = false;
        saved.cue_ms = u64::MAX;
        saved.normalize();
        assert_eq!(saved.scale_percent, 150);
        assert_eq!(saved.preview_fps, 5);
        assert_eq!(saved.cue_ms, 3_600_000);
        saved.smooth_repaint = true;
        let round_trip: EditorDefaults = ron::from_str(&ron::to_string(&saved).unwrap()).unwrap();
        assert_eq!(saved, round_trip);
    }

    #[test]
    fn failed_save_never_arms_startup_playback() {
        use pixel_bk_light::ble::Transfer;
        let mut startup = Startup {
            address: "test".into(),
            transfer: Transfer::Compatible,
            ..Default::default()
        };
        let original = startup.clone();
        let result = update_startup(
            &mut startup,
            |s| &mut s.autoplay,
            true,
            |pending| {
                assert!(pending.autoplay);
                anyhow::bail!("write failed")
            },
        );
        assert!(result.is_err());
        assert!(startup == original);
        update_startup(&mut startup, |s| &mut s.stream, true, |_| Ok(())).unwrap();
        assert!(startup.stream && startup.transfer == Transfer::Compatible && !startup.autoplay);
    }
}
