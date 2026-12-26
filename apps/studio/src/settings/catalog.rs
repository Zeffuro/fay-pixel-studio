use crate::{
    drops::DropMode,
    i18n::I18n,
    theme::{self, Role},
};

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Category {
    #[default]
    General,
    Text,
    Appearance,
    Preview,
    Displays,
    Events,
    Deck,
    Updates,
}

impl Category {
    pub(super) const ALL: [Self; 8] = [
        Self::General,
        Self::Text,
        Self::Appearance,
        Self::Preview,
        Self::Displays,
        Self::Events,
        Self::Deck,
        Self::Updates,
    ];

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::General => "settings-general",
            Self::Text => "sources-field-text",
            Self::Appearance => "settings-appearance",
            Self::Preview => "preview",
            Self::Displays => "outputs",
            Self::Events => "settings-events",
            Self::Deck => "deck-title",
            Self::Updates => "updates-title",
        }
    }

    pub(super) fn entries(self) -> &'static [Setting] {
        use Setting::*;
        match self {
            Self::General => &[
                Locale,
                Scale,
                #[cfg(windows)]
                SignIn,
                Tray,
                SceneCanvas,
                Duration,
                MediaDrop,
                MediaStorage,
                Layout,
                Hotkeys,
            ],
            Self::Text => &[TextDefaults],
            Self::Appearance => &[
                Styles,
                Preset,
                Color(Role::Accent),
                Color(Role::Text),
                Color(Role::Background),
                Color(Role::Panel),
                Color(Role::Control),
                Color(Role::Selection),
                ResetColors,
            ],
            Self::Preview => &[
                PanelLook,
                Sync,
                Refresh,
                Grid,
                Bounds,
                Monitor,
                MonitorTop,
                MonitorLeds,
                ShowPending,
                Leds,
                DrawingLeds,
                ThumbnailLeds,
                DarkOff,
                Vivid,
                Gap,
                Light,
                Bloom,
            ],
            Self::Displays => &[Autoplay, KeepSlots, Stream, Compatible, Devices],
            Self::Events => &[Priorities],
            Self::Deck => &[Deck],
            Self::Updates => &[Updates],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Setting {
    Hotkeys,
    Updates,
    Styles,
    Locale,
    Scale,
    #[cfg(windows)]
    SignIn,
    Tray,
    SceneCanvas,
    Preset,
    Color(Role),
    ResetColors,
    Duration,
    TextDefaults,
    MediaDrop,
    MediaStorage,
    Layout,
    Sync,
    Refresh,
    Grid,
    Bounds,
    Monitor,
    MonitorTop,
    MonitorLeds,
    DrawingLeds,
    ThumbnailLeds,
    ShowPending,
    Leds,
    PanelLook,
    Bloom,
    DarkOff,
    Vivid,
    Gap,
    Light,
    Autoplay,
    KeepSlots,
    Stream,
    Compatible,
    Devices,
    Priorities,
    Deck,
}

impl Setting {
    pub(super) fn text(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Hotkeys => (
                "hotkeys-title",
                "hotkeys-hint",
                "keyboard global shortcuts hotkeys sneltoetsen toetsenbord stop blank resume",
            ),
            Self::Updates => (
                "updates-title",
                "updates-hint",
                "update version github prerelease download restart",
            ),
            Self::Locale => (
                "language",
                "settings-language",
                "dutch engels german spanish french portuguese italian polish",
            ),
            Self::Styles => (
                "settings-styles",
                "styles-hint",
                "presets styles stijlen widgets alerts meldingen voetbal football",
            ),
            Self::Scale => (
                "settings-scale",
                "settings-scale-hint",
                "zoom scale schaal ui font lettertype",
            ),
            #[cfg(windows)]
            Self::SignIn => (
                "settings-signin",
                "settings-signin-hint",
                "windows startup autostart login sign in boot tray minimize",
            ),
            Self::Tray => (
                "settings-tray",
                "settings-tray-hint",
                "tray minimize minimaliseren sluiten",
            ),
            Self::SceneCanvas => (
                "settings-scene-canvas",
                "settings-scene-canvas-hint",
                "scene canvas focus tab jump switch click selectie wisselen",
            ),
            Self::Preset => (
                "settings-theme",
                "settings-theme-hint",
                "preset palette palet light dark licht donker",
            ),
            Self::Color(role) => role.text(),
            Self::ResetColors => (
                "settings-reset-colors",
                "settings-reset-colors-hint",
                "reset restore herstellen",
            ),
            Self::Duration => (
                "settings-duration",
                "settings-duration-hint",
                "tijd timing ms seconden",
            ),
            Self::TextDefaults => (
                "settings-text",
                "settings-text-hint",
                "font size color colour shadow outline spacing scroll speed wrap lettertype grootte kleur schaduw omtrek snelheid doorlopend",
            ),
            Self::MediaStorage => (
                "media-storage",
                "media-storage-hint",
                "import link copy path gif kopiëren koppelen pad",
            ),
            Self::MediaDrop => (
                "settings-drop",
                "settings-drop-hint",
                "drag drop import image afbeelding gif video slepen neerzetten",
            ),
            Self::Layout => (
                "settings-layout",
                "settings-layout-hint",
                "reset restore indeling herstellen dock tabs",
            ),
            Self::Sync => (
                "settings-sync",
                "settings-sync-hint",
                "fps vsync vrr gsync freesync monitor",
            ),
            Self::Refresh => ("settings-fps", "settings-fps-hint", "fps frames snelheid"),
            Self::Grid => ("grid", "settings-grid", "lines lijnen overlay"),
            Self::Bounds => (
                "canvas-bounds",
                "crop-hint",
                "bounding boxes kader alt crop resize",
            ),
            Self::Monitor => (
                "panel-monitor",
                "panel-monitor-hint",
                "output live mini corner hoek",
            ),
            Self::MonitorTop => (
                "monitor-top",
                "monitor-top-hint",
                "preview position top bottom toolbar",
            ),
            Self::MonitorLeds => (
                "monitor-leds",
                "monitor-leds-hint",
                "corner preview mini led gaps hoek",
            ),
            Self::DrawingLeds => (
                "drawing-leds",
                "drawing-leds-hint",
                "pixel editor drawing led gaps tekenen",
            ),
            Self::ThumbnailLeds => (
                "thumbnail-leds",
                "thumbnail-leds-hint",
                "frames thumbnails led gaps pixel editor",
            ),
            Self::ShowPending => (
                "preview-pending",
                "preview-pending-hint",
                "instant hold upload sync latency wachttijd",
            ),
            Self::Leds => ("gaps", "settings-gaps", "leds spacing pixels"),
            Self::PanelLook => (
                "settings-panel-look",
                "settings-panel-look-hint",
                "bk-light action led 64x16",
            ),
            Self::Bloom => ("settings-bloom", "settings-bloom-hint", "bloom gloed lens"),
            Self::Vivid => (
                "settings-vivid",
                "settings-vivid-hint",
                "vivid saturation glow bk-light",
            ),
            Self::DarkOff => (
                "dark-off",
                "dark-off-hint",
                "dark black off pixels shadows zwart donker uit",
            ),
            Self::Gap => (
                "settings-gap",
                "settings-gap-hint",
                "led gaps spacing ledafstand",
            ),
            Self::Light => ("preview-light", "preview-light-hint", "glow gloed led"),
            Self::Autoplay => (
                "autoplay",
                "settings-autoplay",
                "autoplay automatisch opstarten",
            ),
            Self::KeepSlots => (
                "settings-keep",
                "settings-keep-hint",
                "slots quit exit loop afsluiten herhalen",
            ),
            Self::Stream => (
                "stream-frames",
                "settings-stream",
                "live animation animatie",
            ),
            Self::Priorities => (
                "stream-priorities",
                "stream-order",
                "priority football goals twitch chat alerts donations streamelements tipeeestream volgorde voetbal doelpunten",
            ),
            Self::Deck => (
                "deck-enable",
                "deck-hint",
                "streamdeck url website get elgato 18714",
            ),
            Self::Compatible => (
                "transfer-mode",
                "settings-compatible",
                "ble bluetooth chunk mtu confirmed compatibility compatibiliteit bevestiging",
            ),
            Self::Devices => (
                "settings-devices",
                "settings-devices-hint",
                "automatic automatisch slots memory geheugen scan rotation rotatie",
            ),
        }
    }

    pub(super) fn search_terms(self, category: Category, lang: &I18n) -> String {
        let (title, hint, keywords) = self.text();
        let mut text = keywords.to_owned();
        if self == Self::Locale {
            for language in crate::i18n::Language::ALL {
                text.push(' ');
                text.push_str(language.name(""));
            }
        }
        if category == Category::Appearance {
            text.push_str(" theme thema colors colours kleuren ");
        }
        if self == Self::Preset {
            text.push_str(&theme::preset_names(lang));
        }
        for language in lang.search_languages() {
            #[cfg(windows)]
            if self == Self::SignIn {
                for key in ["settings-signin-tray", "settings-signin-tray-hint"] {
                    text.push(' ');
                    text.push_str(&lang.format_in(language, key, None));
                }
            }
            if self == Self::MediaDrop {
                for mode in DropMode::ALL {
                    text.push(' ');
                    text.push_str(&lang.format_in(language, mode.key(), None));
                }
            }
            for key in [category.title(), title, hint] {
                text.push(' ');
                text.push_str(&lang.format_in(language, key, None));
            }
        }
        text.to_lowercase()
    }
}
