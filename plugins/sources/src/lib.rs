#![forbid(unsafe_code)]

pub const EN: &str = include_str!("../locales/en.ftl");
pub const NL: &str = include_str!("../locales/nl.ftl");
pub const DE: &str = include_str!("../locales/de.ftl");
pub const ES: &str = include_str!("../locales/es.ftl");
pub const FR: &str = include_str!("../locales/fr.ftl");
pub const IT: &str = include_str!("../locales/it.ftl");
pub const PL: &str = include_str!("../locales/pl.ftl");
pub const PT_BR: &str = include_str!("../locales/pt-BR.ftl");
pub const RU: &str = include_str!("../locales/ru.ftl");
pub const JA: &str = include_str!("../locales/ja.ftl");
pub const KO: &str = include_str!("../locales/ko.ftl");
pub const ZH_CN: &str = include_str!("../locales/zh-CN.ftl");
pub const ZH_TW: &str = include_str!("../locales/zh-TW.ftl");
pub const TINY5_LICENSE: &str = include_str!("../fonts/OFL-Tiny5.txt");
pub const INTERFACE_FONTS: [(&str, &[u8]); 4] = [
    ("ja", include_bytes!("../fonts/Interface-jp.ttf")),
    ("ko", include_bytes!("../fonts/Interface-kr.ttf")),
    ("zh-CN", include_bytes!("../fonts/Interface-sc.ttf")),
    ("zh-TW", include_bytes!("../fonts/Interface-tc.ttf")),
];

pub mod art;
mod countdown;
mod effects;
mod media;
mod panel;
mod panel_text;
mod particles;
mod pixel_fonts;
mod readouts;
pub use readouts::{Conditions, Counters, WeatherData};
mod progress;
mod solid;
pub mod system_fonts;
mod text;
pub use text::read_text_file;

pub const PANEL_TEXT: &str = "panel-text";
pub const RHYTHM_STYLES: &[Label] = &[
    "rhythm-rainbow",
    "rhythm-stripes",
    "rhythm-spectrum",
    "rhythm-sunset",
    "rhythm-neon",
];
pub use media::{ImagePlacement, import_image, validated_image};
pub use pixel_fonts::CLOCK_FONTS;
pub use text::draw_label;

pub fn tiny5(text: &str) -> (u32, u32, Vec<u8>) {
    label_mask(text, "tiny5", 8)
}

pub fn label_mask(text: &str, font: &str, size_px: u32) -> (u32, u32, Vec<u8>) {
    let strip = text::Strip::for_font(text, &json!({"font": font}), size_px.clamp(1, 64));
    (strip.width as u32, strip.height as u32, strip.mask)
}

use anyhow::Result;
use pixel_core::{Control, Descriptor, Field, Label, Registry};
use serde_json::{Value, json};

fn field(key: &'static str, title: Label, kind: Control) -> Field {
    Field { key, title, kind }
}

pub fn color(value: &Value, fallback: [u8; 3]) -> [u8; 3] {
    serde_json::from_value(value.clone()).unwrap_or(fallback)
}

pub fn register(registry: &mut Registry) -> Result<()> {
    registry.add(Descriptor {
        id: "media",
        title: "sources-media",
        defaults: json!({"path": "", "fit": "fit", "repeat": false, "trim": false}),
        fields: vec![
            field("path", "sources-file", Control::File),
            field(
                "fit",
                "sources-scale-mode",
                Control::Choice(&[
                    ("fit", "sources-fit"),
                    ("cover", "sources-cover"),
                    ("stretch", "sources-stretch"),
                ]),
            ),
            field("repeat", "sources-repeat", Control::Toggle),
            field("trim", "sources-trim", Control::Toggle),
        ],
        prepare: media::prepare,
    })?;
    registry.add(art::descriptor())?;
    registry.add(solid::descriptor())?;
    progress::register(registry)?;
    registry.add(solid::lamp_descriptor())?;
    text::register(registry)?;
    countdown::register(registry)?;
    registry.add(panel_text::descriptor())?;
    panel::register(registry)?;
    registry.add(particles::descriptor())?;
    effects::register(registry)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn frame(
        source: &dyn pixel_core::Source,
        size: (u32, u32),
        ms: u64,
    ) -> Vec<[u8; 4]> {
        let mut pixels = vec![[0; 4]; (size.0 * size.1) as usize];
        source.paint(ms, &mut pixels);
        pixels
    }

    fn localized(id: &str) -> bool {
        let prefix = format!("{id} = ");
        [EN, NL].iter().all(|catalog| {
            catalog.lines().any(|line| {
                line.strip_prefix(&prefix)
                    .is_some_and(|text| !text.trim().is_empty())
            })
        })
    }

    #[test]
    fn bundled_sources_register_bilingual_fields_and_paint_both_orientations() {
        let mut registry = Registry::default();
        register(&mut registry).unwrap();
        assert!(register(&mut registry).is_err());
        for id in [
            "media",
            "pixel-art",
            "progress",
            "text",
            PANEL_TEXT,
            "solid",
            "lamp",
            "pulse",
            "rainbow",
            "matrix",
            "particles",
            "fire",
            "goal",
            "heart",
            "alarm",
            "clock",
            "countdown",
            "date",
            "panel-clock",
            "panel-stopwatch",
            "panel-score",
            "panel-rhythm",
            "panel-rhythm-frame",
        ] {
            let descriptor = registry.get(id).unwrap();
            assert!(localized(descriptor.title));
            for field in &descriptor.fields {
                assert!(localized(field.title));
                if let Control::Choice(choices) = field.kind {
                    assert!(choices.iter().all(|(_, title)| localized(title)));
                }
                if let Control::Indexed(choices) = field.kind {
                    assert!(choices.iter().all(|title| localized(title)));
                }
                assert!(descriptor.defaults.get(field.key).is_some());
            }
            if id == "media" {
                continue;
            }
            for size in [(64, 16), (16, 64), (32, 32)] {
                let source = (descriptor.prepare)(&descriptor.defaults, size).unwrap();
                let pixels = frame(&*source, size, 0);
                if id == "pixel-art" {
                    assert!(!source.animated());
                    assert!(pixels.iter().all(|pixel| *pixel == [0; 4]));
                    continue;
                }
                assert!(
                    pixels
                        .iter()
                        .any(|pixel| pixel[3] > 0 && pixel[..3] != [0; 3]),
                    "{id} {size:?}"
                );
                if id == "solid" {
                    assert!(!source.animated());
                    assert!(pixels.iter().all(|p| *p == [26, 38, 67, 255]));
                }
                if let Some(duration) = source.duration_ms() {
                    let mut later = vec![[0; 4]; 1024];
                    source.paint(duration, &mut later);
                    assert_eq!(pixels, later, "{id} {size:?}");
                    source.paint(duration / 4, &mut later);
                    if id != "alarm" {
                        assert_ne!(pixels, later, "{id} {size:?}");
                    }
                }
            }
        }
    }
}
