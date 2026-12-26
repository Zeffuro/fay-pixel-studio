use fluent_bundle::{FluentArgs, FluentBundle, FluentResource};
use serde::{Deserialize, Serialize};
use std::cell::OnceCell;
use unic_langid::LanguageIdentifier;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    System,
    English,
    Dutch,
    German,
    Spanish,
    French,
    BrazilianPortuguese,
    Italian,
    Polish,
    Russian,
    Japanese,
    Korean,
    SimplifiedChinese,
    TraditionalChinese,
}

type Bundle = FluentBundle<FluentResource>;
type Sources = [&'static str; 24];

macro_rules! catalog {
    ($locale:literal, $id:ident) => {
        [
            include_str!(concat!("../locales/", $locale, "/studio.ftl")),
            include_str!(concat!("../locales/", $locale, "/art.ftl")),
            include_str!(concat!("../locales/", $locale, "/archive.ftl")),
            include_str!(concat!("../locales/", $locale, "/diagnostics.ftl")),
            include_str!(concat!("../locales/", $locale, "/operations.ftl")),
            include_str!(concat!("../locales/", $locale, "/navigation.ftl")),
            include_str!(concat!("../locales/", $locale, "/broadcast.ftl")),
            include_str!(concat!("../locales/", $locale, "/matchday.ftl")),
            include_str!(concat!("../locales/", $locale, "/controls.ftl")),
            include_str!(concat!("../locales/", $locale, "/library.ftl")),
            include_str!(concat!("../locales/", $locale, "/obs-automation.ftl")),
            include_str!(concat!("../locales/", $locale, "/inspector.ftl")),
            include_str!(concat!("../locales/", $locale, "/settings.ftl")),
            include_str!(concat!("../locales/", $locale, "/live.ftl")),
            include_str!(concat!("../locales/", $locale, "/audio.ftl")),
            include_str!(concat!("../locales/", $locale, "/scenes.ftl")),
            include_str!(concat!("../locales/", $locale, "/video.ftl")),
            include_str!(concat!("../locales/", $locale, "/stream.ftl")),
            include_str!(concat!("../locales/", $locale, "/deck.ftl")),
            include_str!(concat!("../locales/", $locale, "/social.ftl")),
            include_str!(concat!("../locales/", $locale, "/weather.ftl")),
            include_str!(concat!("../locales/", $locale, "/schedule.ftl")),
            pixel_sources::$id,
            pixel_football::$id,
        ]
    };
}

impl Language {
    pub const ALL: [Self; 13] = [
        Self::German,
        Self::English,
        Self::Spanish,
        Self::French,
        Self::Italian,
        Self::Dutch,
        Self::Polish,
        Self::BrazilianPortuguese,
        Self::Russian,
        Self::Japanese,
        Self::Korean,
        Self::SimplifiedChinese,
        Self::TraditionalChinese,
    ];

    pub fn name(self, system: &str) -> &str {
        match self {
            Self::System => system,
            Self::English => "English",
            Self::Dutch => "Nederlands",
            Self::German => "Deutsch",
            Self::Spanish => "Español",
            Self::French => "Français",
            Self::Italian => "Italiano",
            Self::Polish => "Polski",
            Self::BrazilianPortuguese => "Português (Brasil)",
            Self::Russian => "Русский",
            Self::Japanese => "日本語",
            Self::Korean => "한국어",
            Self::SimplifiedChinese => "简体中文",
            Self::TraditionalChinese => "繁體中文",
        }
    }

    fn sources(self) -> (&'static str, Sources) {
        match self {
            Self::Dutch => ("nl", catalog!("nl", NL)),
            Self::German => ("de", catalog!("de", DE)),
            Self::Spanish => ("es", catalog!("es", ES)),
            Self::French => ("fr", catalog!("fr", FR)),
            Self::Italian => ("it", catalog!("it", IT)),
            Self::Polish => ("pl", catalog!("pl", PL)),
            Self::BrazilianPortuguese => ("pt-BR", catalog!("pt-BR", PT_BR)),
            Self::Russian => ("ru", catalog!("ru", RU)),
            Self::Japanese => ("ja", catalog!("ja", JA)),
            Self::Korean => ("ko", catalog!("ko", KO)),
            Self::SimplifiedChinese => ("zh-CN", catalog!("zh-CN", ZH_CN)),
            Self::TraditionalChinese => ("zh-TW", catalog!("zh-TW", ZH_TW)),
            Self::English | Self::System => ("en", catalog!("en", EN)),
        }
    }

    fn resolve(system: &str) -> Self {
        let locale = system.split('.').next().unwrap_or("").replace('_', "-");
        let Ok(id) = locale.parse::<LanguageIdentifier>() else {
            return Self::English;
        };
        match id.language.as_str() {
            "nl" => Self::Dutch,
            "de" => Self::German,
            "es" => Self::Spanish,
            "fr" => Self::French,
            "it" => Self::Italian,
            "pl" => Self::Polish,
            "pt" => Self::BrazilianPortuguese,
            "ru" => Self::Russian,
            "ja" => Self::Japanese,
            "ko" => Self::Korean,
            "zh" => match id.script.as_ref().map(|script| script.as_str()) {
                Some("Hant") => Self::TraditionalChinese,
                Some("Hans") => Self::SimplifiedChinese,
                _ if id
                    .region
                    .is_some_and(|r| matches!(r.as_str(), "TW" | "HK" | "MO")) =>
                {
                    Self::TraditionalChinese
                }
                _ => Self::SimplifiedChinese,
            },
            _ => Self::English,
        }
    }

    fn bundle(self) -> Bundle {
        let (locale, sources) = self.sources();
        let mut bundle = Bundle::new(vec![locale.parse().unwrap()]);
        bundle.set_use_isolating(false);
        for source in sources {
            let resource =
                FluentResource::try_new(source.to_owned()).expect("Invalid Fluent catalog");
            bundle
                .add_resource(resource)
                .expect("Conflicting message ID");
        }
        bundle
    }
}

pub struct I18n {
    catalogs: [OnceCell<Bundle>; Language::ALL.len() + 1],
    pub choice: Language,
    system: Language,
}

impl I18n {
    pub fn new(choice: Language) -> Self {
        Self {
            catalogs: std::array::from_fn(|_| OnceCell::new()),
            choice,
            system: Language::resolve(&sys_locale::get_locale().unwrap_or_default()),
        }
    }

    fn current(&self) -> Language {
        match self.choice {
            Language::System => self.system,
            explicit => explicit,
        }
    }

    pub fn search_languages(&self) -> impl Iterator<Item = Language> {
        let current = self.current();
        [Language::English, Language::Dutch]
            .into_iter()
            .chain((!matches!(current, Language::English | Language::Dutch)).then_some(current))
    }

    pub fn t(&self, key: &str) -> String {
        self.format(key, None)
    }

    pub fn dutch(&self) -> bool {
        self.current() == Language::Dutch
    }

    pub fn locale(&self) -> &'static str {
        self.current().sources().0
    }

    pub fn install_fonts(&self, ctx: &eframe::egui::Context) {
        use eframe::egui::{FontData, FontDefinitions};
        let mut definitions = FontDefinitions::default();
        let mut fonts = pixel_sources::INTERFACE_FONTS;
        // Prefer the local form of shared Han characters.
        fonts.sort_by_key(|(locale, _)| *locale != self.locale());
        for (locale, data) in fonts {
            definitions
                .font_data
                .insert(locale.into(), FontData::from_static(data).into());
            for family in definitions.families.values_mut() {
                family.push(locale.into());
            }
        }
        ctx.set_fonts(definitions);
    }

    pub fn picker(&mut self, ui: &mut eframe::egui::Ui) -> eframe::egui::Response {
        let system = self.t("system");
        eframe::egui::ComboBox::from_id_salt("language")
            .selected_text(self.choice.name(&system))
            .width(165.)
            .show_ui(ui, |ui| {
                for language in std::iter::once(Language::System).chain(Language::ALL) {
                    ui.selectable_value(&mut self.choice, language, language.name(&system));
                }
            })
            .response
    }

    pub fn format(&self, key: &str, args: Option<&FluentArgs<'_>>) -> String {
        self.format_in(self.current(), key, args)
    }

    pub fn format_in(
        &self,
        language: Language,
        key: &str,
        args: Option<&FluentArgs<'_>>,
    ) -> String {
        let render = |language: Language| {
            let catalog = self.catalogs[language as usize].get_or_init(|| language.bundle());
            let msg = catalog.get_message(key)?;
            let mut errors = vec![];
            let result = catalog.format_pattern(msg.value()?, args, &mut errors);
            errors.is_empty().then(|| result.into_owned())
        };
        let language = if language == Language::System {
            self.system
        } else {
            language
        };
        render(language)
            .or_else(|| render(Language::English))
            .unwrap_or_else(|| key.to_owned())
    }

    pub fn summary(&self, count: usize, ms: u64) -> String {
        let mut args = FluentArgs::new();
        args.set("count", count);
        args.set("seconds", ms as f64 / 1000.);
        self.format("summary", Some(&args))
    }
    pub fn sent(&self, count: u64, native: bool) -> String {
        let mut args = FluentArgs::new();
        args.set("count", count);
        self.format(if native { "clips-sent" } else { "sent" }, Some(&args))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn bundled_fonts_cover_translated_text_and_language_picker() {
        use eframe::egui::{Context, FontId};
        let ctx = Context::default();
        I18n::new(Language::English).install_fonts(&ctx);
        let mut chars = BTreeSet::new();
        for language in Language::ALL {
            chars.extend(language.name("").chars());
            for source in language.sources().1 {
                chars.extend(source.chars().filter(|c| !c.is_ascii()));
            }
        }
        let _ = ctx.run_ui(Default::default(), |ui| {
            ui.ctx().fonts_mut(|fonts| {
                for id in [FontId::proportional(14.), FontId::monospace(14.)] {
                    // has_glyph rejects the whole face that contains the replacement character.
                    let text = std::iter::once('\u{10ffff}')
                        .chain(chars.iter().copied())
                        .collect();
                    let run = fonts.layout_no_wrap(text, id.clone(), eframe::egui::Color32::WHITE);
                    let glyphs = &run.rows[0].glyphs;
                    let missing: String = glyphs[1..]
                        .iter()
                        .filter(|g| g.uv_rect.min == glyphs[0].uv_rect.min)
                        .map(|g| g.chr)
                        .collect();
                    assert!(missing.is_empty(), "{id:?} missing {missing:?}");
                }
            });
        });
    }

    #[test]
    fn every_translation_formats_without_fallback() {
        let mut args = FluentArgs::new();
        args.set("seconds", 48);
        args.set("written", 3);
        args.set("reused", 4);
        args.set("name", "Café");
        for language in Language::ALL {
            let bundle = language.bundle();
            let (locale, sources) = language.sources();
            for entry in sources.into_iter().flat_map(str::lines) {
                if !entry.starts_with(char::is_alphabetic) {
                    continue;
                }
                let key = entry.split_once('=').unwrap().0.trim();
                let pattern = bundle.get_message(key).unwrap().value().unwrap();
                for count in [0, 1, 2, 5, 21] {
                    args.set("count", count);
                    let mut errors = Vec::new();
                    let value = bundle.format_pattern(pattern, Some(&args), &mut errors);
                    assert!(errors.is_empty(), "{locale}/{key}: {errors:?}");
                    assert!(!value.trim().is_empty(), "{locale}/{key}");
                }
            }
        }
    }

    #[test]
    fn catalogs_and_source_fields_match() {
        let keys = |sources: Sources| {
            sources
                .into_iter()
                .flat_map(str::lines)
                .filter(|s| s.starts_with(char::is_alphabetic))
                .filter_map(|s| s.split_once('=').map(|p| p.0.trim()))
                .collect::<BTreeSet<_>>()
        };
        let ids = keys(Language::English.sources().1);
        for language in Language::ALL {
            let (locale, sources) = language.sources();
            assert_eq!(ids, keys(sources), "{locale}");
            assert_eq!(Language::resolve(locale), language);
        }
        let mut registry = pixel_core::Registry::default();
        pixel_sources::register(&mut registry).unwrap();
        pixel_sources::WeatherData::default()
            .register(&mut registry)
            .unwrap();
        pixel_sources::Counters::default()
            .register(&mut registry)
            .unwrap();
        pixel_football::register(&mut registry).unwrap();
        for desc in registry.iter() {
            assert!(ids.contains(desc.title));
            for f in &desc.fields {
                assert!(ids.contains(f.title));
                if let pixel_core::Control::Choice(options) = f.kind {
                    for (_, id) in options {
                        assert!(ids.contains(id));
                    }
                }
            }
        }
        let mut lang = I18n::new(Language::System);
        lang.system = Language::resolve("nl_BE.UTF-8");
        assert_eq!(lang.summary(1, 8000), "Eén item (8 s)");
        lang.choice = Language::English;
        assert_eq!(lang.summary(6, 48000), "6 cues (48 s)");
        assert_eq!(Language::resolve("de-AT"), Language::German);
        assert_eq!(
            Language::resolve("zh_HK.UTF-8"),
            Language::TraditionalChinese
        );
        assert_eq!(Language::resolve("zh-Hans-TW"), Language::SimplifiedChinese);
        assert_eq!(Language::resolve("zh-Hant"), Language::TraditionalChinese);
        assert_eq!(Language::resolve("zh"), Language::SimplifiedChinese);
        assert_eq!(Language::resolve("und"), Language::English);
    }
}
